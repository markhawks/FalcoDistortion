# Falco Distortion

Pedale distorsore per chitarra e basso, parte della suite **Falco Studio**
per Linux (con Falco Mixer, Falco Recorder e Falco Tuner). Funziona come
applicazione autonoma su PipeWire; il suo motore DSP è una libreria
riutilizzabile, pronta per la futura pedaliera **Falco Effects**.

Stato: **0.1.0 Alpha 1** · Licenza: **AGPL-3.0-or-later** ·
[English](README.md) · [Architettura e decisioni](ARCHITECTURE.md) ·
[Roadmap](ROADMAP.md) · [Changelog](CHANGELOG.md) ·
[Licenze di terze parti](THIRD_PARTY_NOTICES.md)

![Tema Falco Studio, 1920×1080, segnale reale dal server di prova privato](docs/falco-studio.png)

![Tema Space Pirate](docs/space-pirate.png)

![Tema Hellfire, 1366×768](docs/hellfire-1366x768.png)

## Cosa fa

- **Modello circuitale, non un preset di waveshaper**: il fuzz a transistor
  al silicio della famiglia Big Muff Pi. Accoppiamento d'ingresso,
  pre-enfasi Attack, booster d'ingresso con rail asimmetrici, potenziometro
  Sustain, **due stadi di clipping a diodi in retroazione risolti campione
  per campione** (regola trapezoidale + Newton–Raphson sull'equazione di
  Shockley del 1N914, con condensatore di retroazione e di accoppiamento),
  tone stack passivo (miscela passa-basso/passa-alto), stadio di recupero.
  È l'unico circuito implementato oggi; germanio, valvola, Op-Amp e MOSFET
  sono nella [roadmap](ROADMAP.md) e non si possono selezionare.
- **Curva del shaper** modificabile con il mouse (trascina i punti, doppio
  clic per aggiungere o togliere, clic destro per togliere, cinque forme di
  partenza e un tasto di simmetria). Sta fra il booster e gli stadi di
  clipping, quindi cambia il modo in cui il circuito satura; sulla curva si
  vede la zona davvero percorsa dal segnale reale.
- Controlli, tutti collegati al DSP: **Input** (guadagno d'ingresso),
  **Gain** (sustain), **Tone**, **Attack**, **Blend** (pulito/distorto,
  allineato in latenza), **Volume**, **Bass**, **Mid** con **Mid Freq**
  (150 Hz–3 kHz), **Treble**, **Presence**, **Gate** (noise gate con
  isteresi e tenuta), **X-Over** (crossover LR4: bassi puliti sotto
  40–500 Hz, distorsione sopra; per il basso), **Oversampling** 1×/2×/4×/8×
  (half-band polifase, ≈80 dB di attenuazione).
- **True bypass**: da spento l'uscita è una copia esatta dell'ingresso e il
  circuito non gira; acceso/spento con dissolvenza di 10 ms.
- **Preset**: 11 di fabbrica, preset utente salvati come testo in
  `~/.config/falcodistortion/presets/`. Suono, collegamenti e tema vengono
  ripristinati al riavvio.
- **Viste del segnale reale**: oscilloscopio (con trigger, ingresso e uscita
  sovrapposti, zoom automatico comune), misuratori di picco con memoria del
  clip, indicatore del gate, carico DSP, rate/quantum/latenza letti dal grafo
  in funzione. Non viene mai mostrato un segnale artificiale.
- **Modalità test WAV**: un file WAV suonato *attraverso il motore*
  sull'uscita scelta (in loop), quando non hai lo strumento a portata.
- Tre temi: **Falco Studio** (predefinito, l'aspetto di Falco Mixer, Tuner
  e Recorder), **Space Pirate** e **Hellfire**. Inglese e italiano (segue la
  lingua impostata in Falco Mixer).

## PipeWire

Il pedale è un **nodo filtro** PipeWire (`falco-distortion`,
`Audio/Filter`) con un ingresso mono e un'uscita stereo (stesso segnale sui
due canali). Nella barra del titolo scegli il **canale d'ingresso** (per
esempio l'ingresso strumento della scheda USB) e il **dispositivo
d'uscita**; l'app crea solo i due collegamenti che le servono e li toglie
all'uscita o quando cambi scelta. "Collegamento manuale" lascia i
collegamenti a te (pw-link, qpwgraph, Falco Mixer).

Per impostazione predefinita il nodo **non chiede latenza** e segue il grafo
("graph"), per esempio il quantum impostato da Falco Mixer. Dal menu ☰ può
chiedere un quantum di 128 o 256 campioni a 48 kHz tramite `node.latency`:
una richiesta del solo nodo, come fa ogni client a bassa latenza, che sparisce
con il nodo. PipeWire però applica la richiesta più bassa a tutti i nodi
dello stesso driver, quindi anche le altre app su quella scheda girano a quel
quantum, e un dispositivo che non lo regge (visto con il microfono SOF di un
portatile) va in xrun. Le impostazioni globali di PipeWire (quantum, rate,
dispositivi predefiniti, volumi) non vengono mai modificate.

Latenza aggiunta dal pedale: 0 / 21 / 27 / 29 campioni con oversampling
1× / 2× / 4× / 8× (0 / 0,44 / 0,56 / 0,60 ms a 48 kHz), oltre al quantum di
PipeWire e ai buffer della scheda.

## Con Falco Mixer

Falco Mixer rinuncia a un canale hardware letto anche da un altro programma
(che non sia una registrazione). Per questo il pedale mostra chi usa ogni
ingresso ("usato da FalcoMixer"), chiede conferma prima di prendere un
canale così e al primo avvio non ne propone mai uno. Il collegamento
previsto è l'insert: nel pedale scegli solo l'INGRESSO e lascia l'USCITA in
manuale; in Falco Mixer scegli Falco Distortion come sorgente del canale
(serve una versione del Mixer che supporti i pedali Falco), così il Mixer
continua a gestire volume, mute e master di quel canale. Il pedale non
chiede latenza e segue il quantum impostato dal Mixer.

## Compilare ed eseguire (Fedora)

```sh
sudo dnf install rust cargo gtk4-devel pipewire-devel clang-libs pkgconf-pkg-config
cargo build --release
./target/release/falcodistortion            # il pedale
./target/release/falcodistortion --list     # canali d'ingresso e uscite
```

Riga di comando:

```
falcodistortion [--lang en|it] [--theme falco-studio|space-pirate|hellfire] [--size LxA] [--preset NOME] [--engage]
falcodistortion --list
falcodistortion --headless --input CHIAVE --output NOME [--preset NOME] [--engage] [--seconds N] [--wav FILE]
falcodistortion --render IN.wav OUT.wav [--preset NOME]
```

`--render` elabora un WAV senza audio in tempo reale, con lo stesso motore
(uscita float a 32 bit), e stampa livello e THD: utile per confrontare i
preset senza hardware.

Tastiera sul pedale: **Spazio** o **B** = footswitch, **←/→** = preset
precedente / successivo; su una manopola: trascina in verticale
(Shift = fine), rotellina, doppio clic = valore predefinito.

## Installare (RPM, Fedora 45)

Scarica l'RPM dalla
[pagina delle release](https://github.com/markhawks/FalcoDistortion/releases) e:

```sh
sudo dnf install ./falcodistortion-0.1.0-0.1.alpha1.fc45.x86_64.rpm
```

Poi avvia **Falco Distortion** dal desktop, oppure `falcodistortion` da
terminale. Falco Mixer, Tuner e Recorder non sono necessari.

Per costruire l'RPM da te:

```sh
sudo dnf install rpm-build
packaging/build-rpm.sh          # offline, da Cargo.lock; non installa nulla
sudo dnf install target/rpmbuild/RPMS/x86_64/falcodistortion-*.rpm
```

## Test

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --release   # misure DSP, controlli real-time, UI, CLI
bash tests/live.sh                 # server PipeWire privato, collegamenti veri, uscita registrata
bash tests/snapshot.sh CARTELLA    # PNG dei tre temi a 1366×768 e 1920×1080
```

`tests/live.sh` e `tests/snapshot.sh` avviano un **proprio** server
PipeWire in una cartella temporanea, con dispositivi nulli: non toccano mai
la tua sessione, i tuoi dispositivi o la tua configurazione.

Cosa misurano i test automatici (vedi `crates/falco-distortion-dsp/tests/`):
risposte di gain/tone/EQ/frequenza dei medi, crossover (41 Hz resta pulito
mentre 1 kHz distorce), attenuazione del gate, allineamento del blend
(blend 0 = ingresso ritardato, errore < 1e-7), aliasing per fattore di
oversampling (energia inarmonica/armonica −28 / −47 / −65 / −109 dB a
1×/2×/4×/8× con un tono di 2489 Hz a guadagno massimo), effetto di ogni
forma della curva, bypass esatto al bit, nessuna allocazione nel callback
audio, tempo CPU per blocco da 128 campioni.

### Prova manuale con lo strumento (non automatica)

I test automatici usano file e un server PipeWire privato. La prova con
strumento e scheda reali va fatta a mano:

1. Collega basso o chitarra all'ingresso strumento (Hi-Z) della scheda,
   cuffie o monitor alla sua uscita; regola il guadagno d'ingresso della
   scheda in modo che il LED di clip non si accenda quando suoni forte.
2. Avvia `falcodistortion`. Nella barra del titolo scegli **INGRESSO** = il
   canale della scheda con lo strumento (per esempio `… · FL` per l'ingresso
   1) e **USCITA** = la scheda (o le cuffie). Entrambi i riquadri devono
   diventare verdi, **COLLEGATO**.
3. Pedale spento (LED spento): devi sentire lo strumento pulito; il
   misuratore **IN** e la traccia d'ingresso si muovono quando suoni.
4. Clic sul footswitch (o Spazio): LED acceso, la traccia d'uscita
   distorce, senti il fuzz. Gira **GAIN**, **TONE**, **VOLUME**: il suono
   cambia mentre suoni, senza click.
5. Scegli i preset con ◀ ▶: *Doom Bass* e *Bass Blend Growl* per il basso
   (i bassi restano puliti con X-OVER acceso / BLEND sotto il 100 %).
6. Porta **GATE** a circa −50 dB: il fruscio fra le note sparisce, sullo
   scope si accende l'indicazione GATE.
7. Chiudi l'app: il nodo e i suoi collegamenti spariscono da `pw-link -l`.

Se un passo non va, annota i nomi di ingresso/uscita e il messaggio nella
riga di stato in fondo alla finestra.

## Licenza

Falco Distortion è software libero sotto **GNU Affero General Public
License v3.0 o successiva** (vedi [COPYING](COPYING)). Dipendenze e risorse
copiate sono elencate in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
"Big Muff Pi" è un marchio di Electro-Harmonix, citato solo per descrivere
la famiglia di circuiti modellata. Falco Distortion non è affiliato a
Electro-Harmonix e non usa alcun loro marchio, logo o grafica.
