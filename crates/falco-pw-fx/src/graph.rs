// SPDX-License-Identifier: AGPL-3.0-or-later
//! Mirror of the PipeWire graph built from registry globals: nodes, ports,
//! links. Pure logic (no PipeWire calls) so it is unit-tested.
//! The input listing follows Falco Tuner's `falco-pw-input` (same rules:
//! one entry per channel, monitors excluded, port order).
use pipewire::spa::utils::dict::DictRef;
use pipewire::types::ObjectType;
use std::collections::BTreeMap;

/// One channel of a capture device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputPort {
    pub node_name: String,
    pub description: String,
    pub channel: u32,
    pub channels: u32,
    pub position: String,
    /// Other programs reading this channel (e.g. "FalcoMixer"): node
    /// descriptions, recording streams and our own nodes excluded.
    pub users: Vec<String>,
}

impl InputPort {
    /// Persistent identifier: `node.name#POSITION`.
    pub fn key(&self) -> String {
        port_key(&self.node_name, &self.position)
    }
}

pub fn port_key(node_name: &str, position: &str) -> String {
    format!("{node_name}#{position}")
}

/// A playback device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDevice {
    pub node_name: String,
    pub description: String,
    pub channels: Vec<String>,
}

#[derive(Clone, Debug, Default)]
struct Node {
    name: String,
    class: String,
    description: String,
    channels: Option<u32>,
    positions: Vec<String>,
}

#[derive(Clone, Debug)]
struct PortRec {
    node: u32,
    out: bool,
    index: u32,
    channel: String,
    name: String,
    monitor: bool,
}

#[derive(Default, Debug)]
pub struct Graph {
    nodes: BTreeMap<u32, Node>,
    ports: BTreeMap<u32, PortRec>,
    links: BTreeMap<u32, (u32, u32)>,
}

fn is_capture(class: &str) -> bool {
    matches!(
        class,
        "Audio/Source" | "Audio/Source/Virtual" | "Audio/Duplex"
    )
}

fn is_playback(class: &str) -> bool {
    matches!(class, "Audio/Sink" | "Audio/Duplex")
}

/// `"[ FL, FR ]"` or `"FL,FR"` → `["FL", "FR"]`.
pub fn parse_positions(s: &str) -> Vec<String> {
    s.trim_matches(|c: char| c == '[' || c == ']' || c.is_whitespace())
        .split([',', ' '])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

impl Graph {
    /// Record a global. Returns `true` if it is relevant (node, port, link).
    pub fn add(&mut self, id: u32, ty: ObjectType, props: &DictRef) -> bool {
        let get = |k: &str| props.get(k).unwrap_or_default().to_string();
        let num = |k: &str| props.get(k).and_then(|v| v.parse::<u32>().ok());
        match ty {
            ObjectType::Node => {
                self.nodes.insert(
                    id,
                    Node {
                        name: get("node.name"),
                        class: get("media.class"),
                        description: get("node.description"),
                        channels: num("audio.channels"),
                        positions: props
                            .get("audio.position")
                            .map(parse_positions)
                            .unwrap_or_default(),
                    },
                );
            }
            ObjectType::Port => {
                let Some(node) = num("node.id") else {
                    return false;
                };
                self.ports.insert(
                    id,
                    PortRec {
                        node,
                        out: props.get("port.direction") == Some("out"),
                        index: num("port.id").unwrap_or(id),
                        channel: get("audio.channel"),
                        name: get("port.name"),
                        monitor: props.get("port.monitor") == Some("true"),
                    },
                );
            }
            ObjectType::Link => {
                let (Some(o), Some(i)) = (num("link.output.port"), num("link.input.port")) else {
                    return false;
                };
                self.links.insert(id, (o, i));
            }
            _ => return false,
        }
        true
    }

    pub fn remove(&mut self, id: u32) -> bool {
        self.nodes.remove(&id).is_some()
            || self.ports.remove(&id).is_some()
            || self.links.remove(&id).is_some()
    }

    /// Test helpers.
    #[cfg(test)]
    fn node(&mut self, id: u32, name: &str, class: &str, pos: &[&str]) {
        self.nodes.insert(
            id,
            Node {
                name: name.into(),
                class: class.into(),
                description: format!("{name} desc"),
                channels: None,
                positions: pos.iter().map(|s| s.to_string()).collect(),
            },
        );
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn port(
        &mut self,
        id: u32,
        node: u32,
        out: bool,
        index: u32,
        ch: &str,
        name: &str,
        monitor: bool,
    ) {
        self.ports.insert(
            id,
            PortRec {
                node,
                out,
                index,
                channel: ch.into(),
                name: name.into(),
                monitor,
            },
        );
    }

    /// Output ports of a capture node in port order; monitor ports only for
    /// sources that have no other outputs (null-sink based virtual sources).
    fn capture_ports(&self, node: u32) -> Vec<(u32, &PortRec)> {
        let plain = self
            .ports
            .values()
            .any(|p| p.node == node && p.out && !p.monitor);
        let mut v: Vec<(u32, &PortRec)> = self
            .ports
            .iter()
            .filter(|(_, p)| p.node == node && p.out && p.monitor != plain)
            .map(|(&id, p)| (id, p))
            .collect();
        v.sort_by_key(|(_, p)| p.index);
        v
    }

    fn playback_ports(&self, node: u32) -> Vec<(u32, &PortRec)> {
        let mut v: Vec<(u32, &PortRec)> = self
            .ports
            .iter()
            .filter(|(_, p)| p.node == node && !p.out && !p.monitor)
            .map(|(&id, p)| (id, p))
            .collect();
        v.sort_by_key(|(_, p)| p.index);
        v
    }

    fn description(n: &Node) -> String {
        if n.description.is_empty() {
            n.name.clone()
        } else {
            n.description.clone()
        }
    }

    /// One entry per capture channel, sorted by description then channel.
    pub fn inputs(&self, own_prefix: &str) -> Vec<InputPort> {
        let mut out = vec![];
        for (&id, n) in &self.nodes {
            if !is_capture(&n.class) || n.name.is_empty() || n.name.starts_with(own_prefix) {
                continue;
            }
            let mut from_ports: Vec<String> = self
                .capture_ports(id)
                .into_iter()
                .map(|(_, p)| p.channel.clone())
                .collect();
            from_ports.dedup();
            let positions = if !n.positions.is_empty() {
                n.positions.clone()
            } else if !from_ports.is_empty() && from_ports.iter().all(|c| !c.is_empty()) {
                from_ports
            } else if let Some(c) = n.channels {
                if c <= 1 {
                    vec!["MONO".into()]
                } else {
                    (0..c).map(|i| format!("AUX{i}")).collect()
                }
            } else {
                // Ports not announced yet: list the node when they arrive.
                continue;
            };
            let channels = positions.len() as u32;
            let ports = self.capture_ports(id);
            for (i, p) in positions.iter().enumerate() {
                let port = ports
                    .iter()
                    .find(|(_, r)| r.channel == *p)
                    .or_else(|| ports.get(i))
                    .map(|(pid, _)| *pid);
                out.push(InputPort {
                    node_name: n.name.clone(),
                    description: Self::description(n),
                    channel: i as u32,
                    channels,
                    position: p.clone(),
                    users: port
                        .map(|pid| self.users(pid, own_prefix))
                        .unwrap_or_default(),
                });
            }
        }
        out.sort_by(|a, b| (&a.description, a.channel).cmp(&(&b.description, b.channel)));
        out
    }

    /// Nodes fed by `port`, except recording streams and our own nodes.
    fn users(&self, port: u32, own_prefix: &str) -> Vec<String> {
        let mut v: Vec<String> = self
            .links
            .values()
            .filter(|(from, _)| *from == port)
            .filter_map(|(_, to)| self.ports.get(to))
            .filter_map(|p| self.nodes.get(&p.node))
            .filter(|n| n.class != "Stream/Input/Audio" && !n.name.starts_with(own_prefix))
            .map(Self::description)
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// Playback devices with at least one input port.
    pub fn outputs(&self, own_prefix: &str) -> Vec<OutputDevice> {
        let mut out: Vec<OutputDevice> = self
            .nodes
            .iter()
            .filter(|(_, n)| {
                is_playback(&n.class) && !n.name.is_empty() && !n.name.starts_with(own_prefix)
            })
            .filter_map(|(&id, n)| {
                let ports = self.playback_ports(id);
                if ports.is_empty() {
                    return None;
                }
                Some(OutputDevice {
                    node_name: n.name.clone(),
                    description: Self::description(n),
                    channels: ports.iter().map(|(_, p)| p.channel.clone()).collect(),
                })
            })
            .collect();
        out.sort_by(|a, b| a.description.cmp(&b.description));
        out
    }

    fn own_port(&self, me: u32, name: &str) -> Option<u32> {
        self.ports
            .iter()
            .find(|(_, p)| p.node == me && p.name == name)
            .map(|(&id, _)| id)
    }

    /// (capture port, our input port) for `node.name#POSITION`.
    pub fn input_link(&self, key: &str, me: u32) -> Option<(u32, u32)> {
        let (name, pos) = key.rsplit_once('#')?;
        let ours = self.own_port(me, "input")?;
        let (&nid, node) = self
            .nodes
            .iter()
            .find(|(_, n)| n.name == name && is_capture(&n.class))?;
        let ports = self.capture_ports(nid);
        let by_channel = ports
            .iter()
            .find(|(_, p)| p.channel == pos)
            .map(|(id, _)| *id);
        let by_index = || {
            let i = node.positions.iter().position(|p| p == pos).or_else(|| {
                pos.strip_prefix("AUX")
                    .and_then(|n| n.parse().ok())
                    .or((pos == "MONO").then_some(0))
            })?;
            ports.get(i).map(|(id, _)| *id)
        };
        Some((by_channel.or_else(by_index)?, ours))
    }

    /// (our output port, device port) pairs for a playback device: FL and FR
    /// to the device's FL/FR (or first two ports); a mono device gets FL only.
    pub fn output_links(&self, name: &str, me: u32) -> Vec<(u32, u32)> {
        let Some((&nid, _)) = self
            .nodes
            .iter()
            .find(|(_, n)| n.name == name && is_playback(&n.class))
        else {
            return vec![];
        };
        let ports = self.playback_ports(nid);
        let (Some(fl), Some(fr)) = (
            self.own_port(me, "output_FL"),
            self.own_port(me, "output_FR"),
        ) else {
            return vec![];
        };
        let find = |ch: &str, fallback: usize| {
            ports
                .iter()
                .find(|(_, p)| p.channel == ch)
                .or(ports.get(fallback))
                .map(|(id, _)| *id)
        };
        match ports.len() {
            0 => vec![],
            1 => vec![(fl, ports[0].0)],
            _ => {
                let mut v = vec![];
                if let Some(l) = find("FL", 0) {
                    v.push((fl, l));
                }
                if let Some(r) = find("FR", 1)
                    && v.first().is_none_or(|x| x.1 != r)
                {
                    v.push((fr, r));
                }
                v
            }
        }
    }

    pub fn link_id(&self, pair: (u32, u32)) -> Option<u32> {
        self.links
            .iter()
            .find(|(_, l)| **l == pair)
            .map(|(&id, _)| id)
    }

    pub fn link_pair(&self, id: u32) -> Option<(u32, u32)> {
        self.links.get(&id).copied()
    }

    pub fn port_node(&self, port: u32) -> Option<u32> {
        self.ports.get(&port).map(|p| p.node)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph() -> Graph {
        let mut g = Graph::default();
        // Our filter, id 100.
        g.node(100, "falco-distortion", "Audio/Filter", &[]);
        g.port(101, 100, false, 0, "MONO", "input", false);
        g.port(102, 100, true, 0, "FL", "output_FL", false);
        g.port(103, 100, true, 1, "FR", "output_FR", false);
        // Interface with two inputs (M-Track Duo like) and stereo output.
        g.node(1, "alsa_input.mtrack", "Audio/Source", &["FL", "FR"]);
        g.port(11, 1, true, 1, "FR", "capture_FR", false);
        g.port(10, 1, true, 0, "FL", "capture_FL", false);
        g.node(2, "alsa_output.mtrack", "Audio/Sink", &["FL", "FR"]);
        g.port(20, 2, false, 0, "FL", "playback_FL", false);
        g.port(21, 2, false, 1, "FR", "playback_FR", false);
        g.port(22, 2, true, 0, "FL", "monitor_FL", true);
        // Mono sink.
        g.node(3, "mono.sink", "Audio/Sink", &["MONO"]);
        g.port(30, 3, false, 0, "MONO", "playback_MONO", false);
        // An application stream is never listed.
        g.node(4, "player", "Stream/Output/Audio", &["FL", "FR"]);
        g
    }

    #[test]
    fn lists_capture_channels_and_playback_devices() {
        let g = graph();
        let keys: Vec<String> = g
            .inputs("falco-distortion")
            .iter()
            .map(InputPort::key)
            .collect();
        assert_eq!(keys, ["alsa_input.mtrack#FL", "alsa_input.mtrack#FR"]);
        let outs: Vec<String> = g
            .outputs("falco-distortion")
            .into_iter()
            .map(|o| o.node_name)
            .collect();
        assert_eq!(outs, ["alsa_output.mtrack", "mono.sink"]);
    }

    #[test]
    fn links_one_input_channel_and_both_outputs() {
        let g = graph();
        assert_eq!(g.input_link("alsa_input.mtrack#FR", 100), Some((11, 101)));
        assert_eq!(g.input_link("alsa_input.mtrack#FL", 100), Some((10, 101)));
        assert_eq!(g.input_link("missing#FL", 100), None);
        assert_eq!(
            g.output_links("alsa_output.mtrack", 100),
            vec![(102, 20), (103, 21)]
        );
        assert_eq!(g.output_links("mono.sink", 100), vec![(102, 30)]);
        assert!(g.output_links("player", 100).is_empty());
    }

    #[test]
    fn reports_who_else_reads_a_channel() {
        let mut g = graph();
        // Falco Mixer reads FL; a recorder (stream) and we read FR.
        g.node(5, "FalcoMixer", "Audio/Filter", &[]);
        g.port(50, 5, false, 0, "MONO", "bass", false);
        g.node(6, "recorder", "Stream/Input/Audio", &["FL"]);
        g.port(60, 6, false, 0, "FL", "input_FL", false);
        g.links.insert(900, (10, 50));
        g.links.insert(901, (11, 60));
        g.links.insert(902, (11, 101));
        let ins = g.inputs("falco-distortion");
        assert_eq!(ins[0].users, ["FalcoMixer desc"]);
        assert!(ins[1].users.is_empty());
    }

    #[test]
    fn link_bookkeeping() {
        let mut g = graph();
        g.links.insert(500, (10, 101));
        assert_eq!(g.link_id((10, 101)), Some(500));
        assert!(g.remove(500));
        assert_eq!(g.link_id((10, 101)), None);
        assert_eq!(g.port_node(21), Some(2));
    }

    #[test]
    fn positions() {
        assert_eq!(parse_positions("[ FL, FR ]"), ["FL", "FR"]);
        assert_eq!(parse_positions("MONO"), ["MONO"]);
    }
}
