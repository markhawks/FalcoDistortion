# Roadmap — Falco Distortion

## Fatto in 0.1.0 Alpha 1

- Motore DSP indipendente dalla GUI, implementa `falco_pedal::Pedal`.
- Modello circuitale **fuzz al silicio** (famiglia Big Muff Pi): due stadi di
  clipping a diodi risolti per campione, tone stack passivo, Attack, Sustain.
- Curva del shaper modificabile con il mouse, 5 forme iniziali + specchio.
- Input gain, Gain, Tone, Attack, Blend allineato, Volume, Bass, Mid +
  Mid Freq, Treble, Presence, noise gate, crossover LR4, oversampling 1–8×,
  true bypass.
- 11 preset di fabbrica, preset utente, impostazioni persistenti.
- Nodo PipeWire con scelta di ingresso/uscita e richiesta di latenza
  128/256 per-nodo; modalità headless e render offline; test WAV nel pedale.
- GUI a pedale ridimensionabile, temi Space Pirate e Hellfire, EN/IT.

## Prossimi passi

1. **Collaudo con strumento reale** (M-Track Duo, PCM2900C) e taratura
   d'orecchio di preset e range dei controlli.
2. **Altri modelli circuitali**, ciascuno solo quando è un circuito risolto
   (non una curva o un preset), selezionabile dal parametro `Model` già
   presente:
   - fuzz al **germanio** (transistor PNP con polarizzazione sensibile, clip
     morbido e asimmetrico, dipendenza dall'impedenza del pickup);
   - overdrive/distorsore **a valvola** (triodo con griglia, catodo, curva
     di Koren);
   - distorsore **Op-Amp** (guadagno non invertente con diodi verso massa e
     slew-rate);
   - distorsore **MOSFET** (clipping a soglia alta, asimmetria del body
     diode).
3. Accordatura fine del modello al silicio: transistor Ebers–Moll al posto
   del guadagno con saturazione, varianti storiche del tone stack.
4. **Falco Effects**: integrazione di `DistortionPedal` nella pedaliera
   (il contratto `falco-pedal` è già implementato e testato in una `Chain`).
5. Moduli **separati** (non dentro il distorsore): compressore, simulatore
   di amplificatore, simulatore di cassa (IR).
6. Ingresso stereo o doppio mono, MIDI per footswitch e preset, export/import
   dei preset, tooltip con descrizione dei controlli.
7. Pubblicazione: screenshot, AppStream metainfo, Flatpak.
