# Architettura e decisioni — Falco Distortion

## Riferimenti

La richiesta iniziale indicava `Falco_Distortion_Specifiche.md` come
documento di riferimento: **non esiste sul disco** (cercato in tutto il
progetto e negli altri progetti Falco). La specifica usata è la richiesta
stessa: distorsore professionale per chitarra e basso, suite Falco Studio,
PipeWire su Fedora, 48 kHz con quantum 128/256 senza modifiche globali,
modello analogico (prima famiglia: fuzz al silicio Big Muff), GUI a pedale
realistico con due temi, nessuna demo finta, AGPL-3.0-or-later. Se il
documento viene ritrovato va confrontato con quanto segue.

Coerenza con la suite (letti, non modificati): Falco Mixer (tema Studio Dark,
falco, uso di `pw_filter` in `audio.rs`), Falco Tuner (workspace, contratto
`falco-pedal`, i18n, `tests/live.sh` su server privato, packaging RPM).

## Crate

```
falco-pedal            copia identica da Falco Tuner: trait Pedal, Chain
falco-distortion-dsp   motore (nessuna dipendenza esterna)
  params     16 parametri, range, tapering, ParamSet, Controls (atomici)
  curve      curva del shaper (spline monotona a tratti), tabella lock-free
  filters    one-pole, biquad RBJ (f64), LR4, delay, smoothing
  oversample half-band polifase a cascata (Kaiser), 1/2/4/8×
  circuit/   trait Circuit + silicon_fuzz (unico modello reale)
  dynamics   gate, equalizzatore
  engine     catena completa, bypass, blend, crossover, cambi strutturali
  telemetry  picchi, scope, stato verso la GUI (atomici)
  preset     formato testo, 11 preset di fabbrica
  pedal      DistortionPedal: impl falco_pedal::Pedal (per Falco Effects)
  wav, analysis  I/O WAV, misure (Goertzel, THD) per test e --render
falco-pw-fx            nodo pw_filter, scelta ingressi/uscite, link
falco-distortion-ui    faccia del pedale (Cairo), temi, disegni, i18n
falcodistortion        binario: finestra, CLI, impostazioni, preset utente
```

## Percorso del segnale

```
ingresso ─ Input gain ─┬─ [dry, ritardato della latenza dell'oversampling] ──┐
                       │                                                     ├ Blend ─ EQ ─ Gate ─ Volume ─ uscita
                       └─ (X-Over: LR4 → alti) ─ CIRCUITO ─ (+ bassi puliti) ┘
```

Circuito fuzz al silicio (`circuit/silicon_fuzz.rs`), all'interno
dell'oversampling: passa-alto d'ingresso 20 Hz → Attack (high-shelf
1,2 kHz, −6…+12 dB) → booster ×−12 con rail asimmetrici (tanh, +4,2/−3,6 V)
→ **curva del shaper** (±1 = ±4,5 V) → potenziometro Sustain (−62…−6 dB) →
**due stadi di clipping a diodi in retroazione** → decimazione → blocco DC →
tone stack passivo (LP 39 kΩ/10 nF ≈ 408 Hz, HP 4 nF/22 kΩ ≈ 1,8 kHz,
miscelati da Tone) → recovery ×−0,9.

Ogni stadio di clipping è l'ODE dell'amplificatore invertente con diodi
antiparalleli e condensatore in retroazione:
`C·dy/dt = −u/Rin − y/Rf − 2·Is·sinh(y/(n·Vt))` (Rin 10 kΩ, Rf 100 kΩ,
Cf 470 pF, 1N914: Is 2,52 nA, n 1,752), più i condensatori di accoppiamento
(1 µF, 470 nF). È integrata con la regola trapezoidale e risolta a ogni
campione con Newton–Raphson in f64 (≤ 24 iterazioni, passo limitato, di
solito 2–4). Le quattro inversioni rendono l'uscita in fase con l'ingresso.

**Cosa non è**: non è una replica componente per componente di uno schema
commerciale (i transistor sono modellati come guadagno con saturazione, non
con Ebers–Moll), ma i due stadi di clipping, il loro filtraggio e il tone
stack sono risolti come circuiti, non sono curve statiche.

## Decisioni

1. **pw_filter grezzo** (`pipewire::sys`) come Falco Mixer, un ingresso mono
   DSP e due uscite (FL/FR, stesso segnale): `node.autoconnect=false`, i link
   li crea l'app solo verso le scelte dell'utente, con `object.linger=false`
   (spariscono con il client). Nessun `pw-link` esterno: la routing vive nel
   thread PipeWire.
2. **Latenza**: predefinito nessuna richiesta (segue il grafo); a scelta
   `node.latency` 128/48000 o 256/48000. Motivo: PipeWire applica la
   richiesta più bassa a tutto il gruppo dello stesso driver; con 128 il
   microfono SOF del portatile usato da Falco Mixer andava in overrun
   continui (prova reale del 2026-12-29), disturbando il Mixer. Nessuna modifica a `clock.force-quantum`, rate o default.
3. **Comunicazione GUI ↔ RT senza lock**: parametri come `AtomicU32` (bit di
   f32), curva come 1025 atomici con versione, telemetria con `fetch_max`.
   Nel thread audio i parametri sono smussati (`Smoothed`) per blocchi di 64
   campioni.
4. **Cambi strutturali** (fattore di oversampling, crossover, modello):
   dissolvenza di 5 ms in uscita, reset, dissolvenza in entrata. Tutti gli
   oversampler sono preallocati: niente allocazioni nel callback.
5. **True bypass**: dissolvenza di 10 ms, poi copia esatta e circuito fermo.
6. **Blend allineato**: il ramo pulito è ritardato della latenza intera
   dell'oversampling (0/21/27/29 campioni), così blend 50 % non crea comb
   filter (verificato in `blend_is_an_exact_mix_of_aligned_paths`).
7. **Rate**: il motore nasce a 48 kHz; se il grafo gira a un altro rate, il
   thread di controllo prepara un nuovo motore e lo scambia con `try_lock`
   (nel frattempo passthrough). Il vecchio motore viene liberato fuori dal
   thread RT.
8. **WAV di prova**: il file è decodificato e ricampionato nel thread GUI,
   passato come `Arc<[f32]>`; il thread RT clona l'Arc (nessuna allocazione)
   e il vecchio viene trattenuto finché l'RT non conferma.
9. **Faccia del pedale** in Cairo su una tela logica 1600×1000 scalata alla
   finestra (letterbox), strato statico in cache, ridisegno a 30 Hz. La
   barra del titolo usa il CSS Studio Dark di Falco Mixer (copia identica).
10. **Temi**: Falco Studio (predefinito: pannello antracite, bordi sottili,
    accenti ciano, display verde su vetro teal, come Falco Mixer/Tuner/
    Recorder), Space Pirate (nero metallico, filetto cremisi, stelle, pianeta;
    il teschio alato è stato tolto su richiesta dell'utente il 2026-12-29) e
    Hellfire (nero metallico, fiamme stilizzate generate). Grafica originale.
14. **Convivenza con Falco Mixer**: il Mixer rinuncia a un canale hardware
    letto anche da un altro programma non di registrazione (regola in
    `FalcoMixer/src/routing.rs`, `choices`). Il pedale quindi: elenca chi usa
    ogni canale (`InputPort::users`), lo mostra nel selettore, chiede
    conferma prima di prendere un canale usato da altri, al primo avvio non
    propone mai canali occupati e non chiede latenza (segue il quantum
    scelto dal Mixer). L'uso previsto con il Mixer è l'insert: il Mixer
    sceglie Falco Distortion come sorgente del canale e collega lui l'uscita
    (modifica del Mixer richiesta a parte).
11. **Persistenza**: `~/.config/falcodistortion/settings` e `presets/*.preset`,
    testo chiave=valore, scritture atomiche. I preset di fabbrica non si
    sovrascrivono né si eliminano.
12. **Lingua**: inglese predefinito, italiano; segue
    `~/.config/falcomixer/language` se `~/.config/falcodistortion/language`
    non esiste.
13. **Primo avvio** (nessun file di impostazioni): propone il canale 1
    della prima interfaccia USB e la sua uscita; mai un microfono del
    portatile (con un microfono la barra avvisa del larsen).

## Verifiche

Automatiche (eseguite, superate):

- `cargo test --workspace --release`: 27 unit DSP, 19 test oggettivi
  (risposte di gain, tone, EQ, mid freq, crossover, gate, blend, aliasing,
  curve, bypass), 2 test real-time (nessuna allocazione nel callback anche
  durante cambi di preset/oversampling/curva; tempo CPU: ≈4,7 % di un core a
  4×, ≈8,4 % a 8× per blocchi da 128 a 48 kHz), test di pw-fx, UI e CLI.
- `tests/live.sh`: server PipeWire privato con dispositivi nulli; il nodo
  collega da solo ingresso e uscita; uscita registrata e misurata: bypass
  THD 0,01 %, Classic Muff THD ≈25 % con +7 dB, modalità WAV uguale;
  nessun link residuo dopo la chiusura.
- `tests/snapshot.sh`: finestra reale su server privato con segnale vero,
  entrambi i temi a 1366×768 e 1920×1080 (PNG controllati a vista).

**Non verificato** (richiede l'utente): suono con strumento e interfaccia
reali (procedura nel README, "Manual test with an instrument"), latenza
percepita, xrun sotto carico reale, prova su schermi HiDPI.
