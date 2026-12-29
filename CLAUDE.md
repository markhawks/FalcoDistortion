# CLAUDE.md

Le regole del progetto sono in [AGENTS.md](AGENTS.md): valgono anche per
Claude Code. Riassunto operativo:

- Build: `cargo build --release`; esecuzione: `./target/release/falcodistortion`.
- Verifiche obbligatorie prima di consegnare: fmt, clippy `-D warnings`,
  `cargo test --workspace --release`, `bash tests/live.sh`,
  `bash tests/snapshot.sh DIR` (guarda le immagini).
- Mai eseguire prove audio sul grafo PipeWire dell'utente senza chiederlo:
  usa i server privati degli script in `tests/`.
- Nessuna nuova libreria senza autorizzazione; nessuna modifica agli altri
  progetti Falco; nessuna modifica globale a PipeWire.
