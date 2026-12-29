# Falco Distortion

Leggi `README.md`, `ARCHITECTURE.md` (decisioni) e `ROADMAP.md` (stato e
futuro) prima di intervenire. Controlla `git status` e preserva le modifiche
locali. Il documento `Falco_Distortion_Specifiche.md` citato nella richiesta
iniziale non era presente: la specifica di riferimento è stata la richiesta
stessa, riassunta in `ARCHITECTURE.md`.

- Workspace Cargo, Rust stabile edition 2024, GTK4 0.11.5 (`v4_10`),
  `pipewire` 0.10.1: stesse versioni di Falco Mixer, Recorder e Tuner.
  **Nessuna nuova libreria senza autorizzazione esplicita dell'utente**;
  verifica la licenza di ogni dipendenza e aggiorna
  `THIRD_PARTY_NOTICES.md`.
- Separazione obbligatoria:
  - `falco-distortion-dsp`: motore DSP, nessuna dipendenza esterna (solo la
    copia di `falco-pedal`); niente GTK, niente PipeWire. È il pezzo che
    andrà nella pedaliera Falco Effects.
  - `falco-pw-fx`: unico crate che parla con PipeWire.
  - `falco-distortion-ui`: unico crate GTK/Cairo della faccia del pedale.
  - `falcodistortion`: binario, colla, impostazioni e preset su disco.
- Percorso audio (callback PipeWire, `Engine::process`, circuiti): nessuna
  allocazione, lock bloccante, I/O, log o chiamata GTK. Il test
  `realtime.rs` lo verifica con un allocatore contatore: tienilo verde.
- Non cambiare quantum, rate, default o volumi globali di PipeWire. Il nodo
  può solo *chiedere* `node.latency`. Crea e rimuovi solo i link creati da
  noi.
- Niente demo finte: ogni controllo deve agire sul DSP, misuratori e scope
  mostrano solo il segnale reale (`Telemetry`). Un nuovo modello circuitale
  si dichiara tale solo se è un circuito risolto, non una variazione di
  curva o un preset (vedi `circuit::PLANNED`).
- Compressore, simulatore di amplificatore e di cassa sono moduli separati
  futuri: non metterli dentro il distorsore.
- Non modificare Falco Mixer, Recorder, Tuner senza autorizzazione.
  Copie identiche: `crates/falco-pedal/` (da Tuner) e
  `crates/falco-distortion-ui/assets/falcomixer/` (da Mixer); se cambiano
  all'origine, ricopiarle (sha256 identico).
- Nessun marchio, logo o grafica protetti. Fiamme, stelle, pianeta e
  l'icona sono disegnati in codice (`draw.rs`) o SVG originali.
- Prima di consegnare: `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace --release`, `bash tests/live.sh`,
  `bash tests/snapshot.sh DIR` e guarda i PNG. Aggiorna test e
  `CHANGELOG.md` per ogni cambio di comportamento.
- Distingui sempre prove automatiche (file, server PipeWire privato) e
  collaudo con strumento e interfaccia reali. Non dichiarare collaudato ciò
  che non lo è.
- Non fare commit o push senza richiesta.
