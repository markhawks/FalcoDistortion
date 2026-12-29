// SPDX-License-Identifier: AGPL-3.0-or-later
//! PipeWire side of a Falco Studio effect: one realtime filter node with a
//! mono input port and two output ports (FL, FR carry the same signal),
//! the list of capture channels and playback devices, and the links between
//! the chosen ones and the filter.
//!
//! Design rules (shared with the rest of the suite):
//! - no global setting is changed (quantum, rate, defaults, volumes); the
//!   node only *requests* a latency (`node.latency`, optional: by default none),
//!   like any low-latency client, and the request disappears with the node;
//! - the processing runs in the graph's data thread (`RT_PROCESS`): input
//!   and output in the same cycle, no extra buffering;
//! - links are created by this client, not persistent (`object.linger =
//!   false`): they vanish when the app exits or crashes; links made by other
//!   programs are never touched;
//! - never falls back to another device: if the chosen one disappears the
//!   side waits until **that** device comes back;
//! - monitor ports are never offered as inputs (no feedback from outputs).
mod graph;

pub use graph::{Graph, InputPort, OutputDevice, parse_positions, port_key};

use pipewire as pw;
use pw::{spa::sys as spa, sys as pws};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::{CString, c_void};
use std::ptr;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

/// Called on the PipeWire data thread once per graph cycle: `input` (zeros
/// when nothing is linked), `out` to fill, sample rate. Must be real-time
/// safe: no allocation, lock, I/O or logging.
pub type ProcessFn = Box<dyn FnMut(&[f32], &mut [f32], u32) + Send>;

/// Largest cycle handled (PipeWire's maximum quantum is 8192).
pub const MAX_FRAMES: usize = 8192;

#[derive(Clone, Debug)]
pub struct Options {
    pub app_name: String,
    pub app_id: String,
    /// `node.name` of the filter; also the prefix excluded from listings.
    pub node_name: String,
    pub node_description: String,
    /// `node.latency` request, e.g. `128/48000`; `None` = no request.
    pub latency: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Side {
    /// Nothing chosen: links left to the user (pw-link, qpwgraph, Mixer).
    Manual,
    /// Chosen device not present right now.
    Waiting,
    /// Links requested, not confirmed by the server yet.
    Connecting,
    Linked,
    Failed(String),
}

#[derive(Debug)]
pub enum Cmd {
    /// Capture channel key (`node.name#POSITION`) or `None` for manual.
    Input(Option<String>),
    /// Playback device `node.name` or `None` for manual.
    Output(Option<String>),
    Latency(Option<String>),
    Quit,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Devices {
        inputs: Vec<InputPort>,
        outputs: Vec<OutputDevice>,
    },
    /// The filter node exists in the graph with this id.
    Ready(u32),
    Links {
        input: Side,
        output: Side,
    },
    /// Fatal: PipeWire unreachable or the filter failed.
    Fatal(String),
}

pub struct Handle {
    cmd: pw::channel::Sender<Cmd>,
    pub events: mpsc::Receiver<Event>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Handle {
    pub fn send(&self, c: Cmd) {
        let _ = self.cmd.send(c);
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.cmd.send(Cmd::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Start the PipeWire thread with the filter. `input`/`output` are the
/// initial choices (restored from settings).
pub fn spawn(
    opts: Options,
    process: ProcessFn,
    input: Option<String>,
    output: Option<String>,
) -> Handle {
    let (cmd, rx) = pw::channel::channel::<Cmd>();
    let (tx, events) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name(format!("{}-pipewire", opts.node_name))
        .spawn(move || {
            if let Err(e) = run(rx, tx.clone(), opts, process, input, output) {
                let _ = tx.send(Event::Fatal(e));
            }
        })
        .expect("cannot start the PipeWire thread");
    Handle {
        cmd,
        events,
        thread: Some(thread),
    }
}

// ---------------------------------------------------------------------------
// Realtime filter (raw libpipewire: pipewire-rs 0.10 has no safe pw_filter).

struct RtData {
    input: *mut c_void,
    outputs: [*mut c_void; 2],
    process: ProcessFn,
    zeros: Vec<f32>,
    scratch: Vec<f32>,
}

// SAFETY: PipeWire calls `on_process` for this filter serially on its data
// thread. `RtData` lives in a Box owned by `Filter`, which destroys the
// filter (stopping the callbacks) before dropping the box. DSP port buffers
// hold `n` floats as requested by `pw_filter_get_dsp_buffer`.
unsafe extern "C" fn on_process(data: *mut c_void, pos: *mut spa::spa_io_position) {
    if data.is_null() || pos.is_null() {
        return;
    }
    unsafe {
        let d = &mut *data.cast::<RtData>();
        let clock = &(*pos).clock;
        let n = (clock.duration as usize).min(MAX_FRAMES);
        if n == 0 {
            return;
        }
        let rate = clock.rate.denom;
        let inp = pws::pw_filter_get_dsp_buffer(d.input, n as u32).cast::<f32>();
        let input: &[f32] = if inp.is_null() {
            &d.zeros[..n]
        } else {
            std::slice::from_raw_parts(inp, n)
        };
        let out = &mut d.scratch[..n];
        (d.process)(input, out, rate);
        for p in d.outputs {
            let o = pws::pw_filter_get_dsp_buffer(p, n as u32).cast::<f32>();
            if !o.is_null() {
                ptr::copy_nonoverlapping(out.as_ptr(), o, n);
            }
        }
    }
}

struct Filter {
    raw: *mut pws::pw_filter,
    _events: Box<pws::pw_filter_events>,
    _data: Box<RtData>,
}

impl Drop for Filter {
    fn drop(&mut self) {
        // SAFETY: created by pw_filter_new_simple, destroyed once; after
        // this no callback uses `_data`.
        unsafe { pws::pw_filter_destroy(self.raw) }
    }
}

fn cstr(s: &str) -> CString {
    CString::new(s.replace('\0', " ")).unwrap_or_default()
}

impl Filter {
    fn new(lp: &pw::loop_::Loop, opts: &Options, process: ProcessFn) -> Result<Self, String> {
        // SAFETY: fields zeroed as PW_FILTER_EVENTS_INIT does; properties are
        // handed over to PipeWire; events and data stay on the heap for the
        // filter's lifetime.
        unsafe {
            let mut events: Box<pws::pw_filter_events> = Box::new(std::mem::zeroed());
            events.process = Some(on_process);
            let mut data = Box::new(RtData {
                input: ptr::null_mut(),
                outputs: [ptr::null_mut(); 2],
                process,
                zeros: vec![0.0; MAX_FRAMES],
                scratch: vec![0.0; MAX_FRAMES],
            });
            let props = pws::pw_properties_new(ptr::null(), ptr::null::<i8>());
            let set = |k: &str, v: &str| {
                let (k, v) = (cstr(k), cstr(v));
                pws::pw_properties_set(props, k.as_ptr(), v.as_ptr());
            };
            set("media.type", "Audio");
            set("media.category", "Filter");
            set("media.role", "DSP");
            set("media.class", "Audio/Filter");
            set("node.name", &opts.node_name);
            set("node.description", &opts.node_description);
            set("application.name", &opts.app_name);
            set("application.id", &opts.app_id);
            set("node.autoconnect", "false");
            set("node.dont-reconnect", "true");
            if let Some(l) = &opts.latency {
                set("node.latency", l);
            }
            let name = cstr(&opts.app_name);
            let raw = pws::pw_filter_new_simple(
                lp.as_raw_ptr(),
                name.as_ptr(),
                props,
                &*events,
                ptr::from_mut(&mut *data).cast(),
            );
            if raw.is_null() {
                return Err("PipeWire filter unavailable".into());
            }
            // From here `f` owns everything; its Drop destroys the filter
            // before the data box. Nothing runs before `pw_filter_connect`.
            let mut f = Filter {
                raw,
                _events: events,
                _data: data,
            };
            let port = |dir, name: &str, channel: Option<&str>| {
                let p = pws::pw_properties_new(ptr::null(), ptr::null::<i8>());
                for (k, v) in [
                    ("format.dsp", "32 bit float mono audio"),
                    ("port.name", name),
                    ("audio.channel", channel.unwrap_or("MONO")),
                ] {
                    let (k, v) = (cstr(k), cstr(v));
                    pws::pw_properties_set(p, k.as_ptr(), v.as_ptr());
                }
                pws::pw_filter_add_port(
                    raw,
                    dir,
                    pws::pw_filter_port_flags_PW_FILTER_PORT_FLAG_MAP_BUFFERS,
                    0,
                    p,
                    ptr::null_mut(),
                    0,
                )
            };
            f._data.input = port(spa::SPA_DIRECTION_INPUT, "input", None);
            f._data.outputs = [
                port(spa::SPA_DIRECTION_OUTPUT, "output_FL", Some("FL")),
                port(spa::SPA_DIRECTION_OUTPUT, "output_FR", Some("FR")),
            ];
            if f._data.input.is_null() || f._data.outputs.iter().any(|p| p.is_null()) {
                return Err("cannot create the filter ports".into());
            }
            if pws::pw_filter_connect(
                raw,
                pws::pw_filter_flags_PW_FILTER_FLAG_RT_PROCESS,
                ptr::null_mut(),
                0,
            ) < 0
            {
                return Err("cannot connect the filter".into());
            }
            Ok(f)
        }
    }

    fn node_id(&self) -> Option<u32> {
        // SAFETY: valid filter pointer.
        let id = unsafe { pws::pw_filter_get_node_id(self.raw) };
        (id != spa::SPA_ID_INVALID).then_some(id)
    }

    fn failed(&self) -> Option<String> {
        let mut err: *const std::os::raw::c_char = ptr::null();
        // SAFETY: valid filter pointer; the error string is owned by PipeWire.
        let st = unsafe { pws::pw_filter_get_state(self.raw, &mut err) };
        if st == pws::pw_filter_state_PW_FILTER_STATE_ERROR {
            let msg = if err.is_null() {
                "filter error".to_string()
            } else {
                unsafe { std::ffi::CStr::from_ptr(err) }
                    .to_string_lossy()
                    .into_owned()
            };
            return Some(msg);
        }
        None
    }

    fn set_latency(&self, latency: Option<&str>) {
        // An empty value removes the request.
        let v = cstr(latency.unwrap_or(""));
        let k = cstr("node.latency");
        let item = spa::spa_dict_item {
            key: k.as_ptr(),
            value: v.as_ptr(),
        };
        let dict = spa::spa_dict {
            flags: 0,
            n_items: 1,
            items: &item,
        };
        // SAFETY: valid filter; dict and strings live during the call.
        unsafe {
            pws::pw_filter_update_properties(
                self.raw,
                ptr::null_mut(),
                ptr::from_ref(&dict).cast(),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Control loop: registry, links, commands.

struct Created {
    _proxy: pw::link::Link,
}

struct State {
    graph: Graph,
    node_id: Option<u32>,
    input: Option<String>,
    output: Option<String>,
    /// Links this client created: (output port id, input port id) → proxy.
    ours: BTreeMap<(u32, u32), Created>,
    published: Option<(Vec<InputPort>, Vec<OutputDevice>)>,
    sides: Option<(Side, Side)>,
    failures: BTreeMap<(u32, u32), String>,
}

fn reconcile(
    s: &mut State,
    core: &pw::core::CoreRc,
    registry: &pw::registry::RegistryRc,
    tx: &mpsc::Sender<Event>,
    node_prefix: &str,
) {
    let devices = (s.graph.inputs(node_prefix), s.graph.outputs(node_prefix));
    if s.published.as_ref() != Some(&devices) {
        let _ = tx.send(Event::Devices {
            inputs: devices.0.clone(),
            outputs: devices.1.clone(),
        });
        s.published = Some(devices);
    }
    let Some(me) = s.node_id else {
        return;
    };
    // Wanted links for each side.
    let in_side: Option<Vec<(u32, u32)>> = s.input.as_ref().map(|key| {
        s.graph
            .input_link(key, me)
            .map(|p| vec![p])
            .unwrap_or_default()
    });
    let out_side: Option<Vec<(u32, u32)>> =
        s.output.as_ref().map(|name| s.graph.output_links(name, me));
    let wanted: Vec<(u32, u32)> = in_side
        .iter()
        .chain(out_side.iter())
        .flatten()
        .copied()
        .collect();
    // Drop ours that are no longer wanted.
    let stale: Vec<(u32, u32)> = s
        .ours
        .keys()
        .filter(|k| !wanted.contains(k))
        .copied()
        .collect();
    for k in stale {
        if let Some(id) = s.graph.link_id(k) {
            let _ = registry.destroy_global(id);
        }
        s.ours.remove(&k);
        s.failures.remove(&k);
    }
    // Create missing ones (unless the server already has the same link).
    for &(op, ip) in &wanted {
        if s.ours.contains_key(&(op, ip)) || s.graph.link_id((op, ip)).is_some() {
            continue;
        }
        let (Some(on), Some(inode)) = (s.graph.port_node(op), s.graph.port_node(ip)) else {
            continue;
        };
        let props = pw::properties::properties! {
            "link.output.node" => on.to_string(),
            "link.output.port" => op.to_string(),
            "link.input.node" => inode.to_string(),
            "link.input.port" => ip.to_string(),
            "object.linger" => "false",
        };
        match core.create_object::<pw::link::Link>("link-factory", &props) {
            Ok(l) => {
                s.ours.insert((op, ip), Created { _proxy: l });
            }
            Err(e) => {
                s.failures.insert((op, ip), e.to_string());
            }
        }
    }
    let side = |chosen: bool, links: &Option<Vec<(u32, u32)>>| -> Side {
        if !chosen {
            return Side::Manual;
        }
        let l = links.as_deref().unwrap_or(&[]);
        if l.is_empty() {
            return Side::Waiting;
        }
        if let Some(e) = l.iter().find_map(|k| s.failures.get(k)) {
            return Side::Failed(e.clone());
        }
        if l.iter().all(|&k| s.graph.link_id(k).is_some()) {
            Side::Linked
        } else {
            Side::Connecting
        }
    };
    let sides = (
        side(s.input.is_some(), &in_side),
        side(s.output.is_some(), &out_side),
    );
    if s.sides.as_ref() != Some(&sides) {
        let _ = tx.send(Event::Links {
            input: sides.0.clone(),
            output: sides.1.clone(),
        });
        s.sides = Some(sides);
    }
}

fn run(
    rx: pw::channel::Receiver<Cmd>,
    tx: mpsc::Sender<Event>,
    opts: Options,
    process: ProcessFn,
    input: Option<String>,
    output: Option<String>,
) -> Result<(), String> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| e.to_string())?;
    let context = pw::context::ContextRc::new(&mainloop, None).map_err(|e| e.to_string())?;
    let core = context
        .connect_rc(None)
        .map_err(|e| format!("PipeWire: {e}"))?;
    let registry = core.get_registry_rc().map_err(|e| e.to_string())?;
    let filter = Filter::new(mainloop.loop_(), &opts, process)?;
    let state = Rc::new(RefCell::new(State {
        graph: Graph::default(),
        node_id: None,
        input,
        output,
        ours: BTreeMap::new(),
        published: None,
        sides: None,
        failures: BTreeMap::new(),
    }));
    let prefix = Rc::new(opts.node_name.clone());

    let (ml, t) = (mainloop.downgrade(), tx.clone());
    let _core_listener = core
        .add_listener_local()
        .error(move |id, _seq, _res, message| {
            if id == 0 {
                let _ = t.send(Event::Fatal(message.to_string()));
                if let Some(ml) = ml.upgrade() {
                    ml.quit();
                }
            }
        })
        .register();

    let (st, t, c, r, p) = (
        state.clone(),
        tx.clone(),
        core.clone(),
        registry.clone(),
        prefix.clone(),
    );
    let (st2, t2, c2, r2, p2) = (
        state.clone(),
        tx.clone(),
        core.clone(),
        registry.clone(),
        prefix.clone(),
    );
    let _registry_listener = registry
        .add_listener_local()
        .global(move |obj| {
            let Some(props) = obj.props else { return };
            let mut s = st.borrow_mut();
            if s.graph.add(obj.id, obj.type_.clone(), props) {
                reconcile(&mut s, &c, &r, &t, &p);
            }
        })
        .global_remove(move |id| {
            let mut guard = st2.borrow_mut();
            let s = &mut *guard;
            let pair = s.graph.link_pair(id);
            if s.graph.remove(id) {
                // A link of ours that went away (device gone, or removed by
                // another program): forget the proxy; reconcile recreates it
                // if it is still wanted and its ports exist.
                if let Some(k) = pair {
                    s.ours.remove(&k);
                }
                let graph = &s.graph;
                s.ours.retain(|k, _| {
                    graph.port_node(k.0).is_some() && graph.port_node(k.1).is_some()
                });
                reconcile(s, &c2, &r2, &t2, &p2);
            }
        })
        .register();

    // Poll the filter: node id once exported, errors.
    let (st, t, c, r, p) = (
        state.clone(),
        tx.clone(),
        core.clone(),
        registry.clone(),
        prefix.clone(),
    );
    let filter = Rc::new(filter);
    let f = filter.clone();
    let ml = mainloop.downgrade();
    let timer = mainloop.loop_().add_timer(move |_| {
        if let Some(e) = f.failed() {
            let _ = t.send(Event::Fatal(e));
            if let Some(ml) = ml.upgrade() {
                ml.quit();
            }
            return;
        }
        let mut s = st.borrow_mut();
        if s.node_id.is_none()
            && let Some(id) = f.node_id()
        {
            s.node_id = Some(id);
            let _ = t.send(Event::Ready(id));
        }
        // Periodic reconcile also retries links that failed.
        s.failures.clear();
        reconcile(&mut s, &c, &r, &t, &p);
    });
    let _ = timer.update_timer(
        Some(Duration::from_millis(50)),
        Some(Duration::from_millis(500)),
    );

    let (st, t, c, r, p, ml, f) = (
        state.clone(),
        tx.clone(),
        core.clone(),
        registry.clone(),
        prefix.clone(),
        mainloop.downgrade(),
        filter.clone(),
    );
    let _commands = rx.attach(mainloop.loop_(), move |cmd| {
        let mut s = st.borrow_mut();
        match cmd {
            Cmd::Input(k) => s.input = k,
            Cmd::Output(o) => s.output = o,
            Cmd::Latency(l) => f.set_latency(l.as_deref()),
            Cmd::Quit => {
                if let Some(ml) = ml.upgrade() {
                    ml.quit();
                }
                return;
            }
        }
        s.sides = None;
        reconcile(&mut s, &c, &r, &t, &p);
    });

    mainloop.run();
    // Links first (they reference the filter's ports), then the filter.
    for k in state.borrow().ours.keys() {
        if let Some(id) = state.borrow().graph.link_id(*k) {
            let _ = registry.destroy_global(id);
        }
    }
    state.borrow_mut().ours.clear();
    drop(timer);
    drop(filter);
    Ok(())
}
