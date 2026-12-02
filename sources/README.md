# Sorgenti di zkWasm e programmi WebAssembly

Il [prover](zkwasm/) costruisce la prova dell’esecuzione. Il [programma WebAssembly](workloads/) definisce il calcolo da dimostrare. Nelle campagne abbiamo variato il programma, il profilo del prover e la dimensione del circuito per misurarne separatamente gli effetti su tempo e memoria.

Per il [confronto tra i tre Raspberry](../results/tabelle/summary-totale-5-workload-k12.csv) abbiamo usato **low-k-checked a K12** con cinque programmi. La FFT dinamica e la continuation appartengono a esperimenti separati.

[Profili zkWasm](#profili-zkwasm) · [Programmi WebAssembly](#programmi-webassembly) · [Compilazione](#compilazione-e-build-archiviate) · [Guida alle campagne](../README.md#guida-agli-output)

## Profili zkWasm

Le prime cinque cartelle contengono lo stesso motore Rust con opzioni di compilazione diverse. La sesta contiene anche modifiche al motore. Le cartelle rappresentano i profili ricavati dai sorgenti disponibili. Non ricostruiscono la cronologia delle revisioni.

K determina la dimensione del dominio Halo2, pari a 2ᵏ righe. Il [K minimo](zkwasm/low-k-checked/crates/zkwasm/src/circuits/mod.rs#L42) indica da quale dimensione il profilo è abilitato. La possibilità di generare una prova dipende anche dal programma, dagli input e dalla lunghezza della traccia.

| Profilo | K minimo | Caratteristica e uso |
|---|---:|---|
| [standard](zkwasm/standard/) | 18 | Configurazione di riferimento con timer. La tabella delle operazioni bit a bit lavora su gruppi di 8 bit. |
| [compact](zkwasm/compact/) | 16 | Usa gruppi di 4 bit e dimensiona la parte iniziale della tabella del programma in base a istruzioni e salti. Riduce lo spazio fisso richiesto dal circuito. Usato sul Pi 5 anche a K16. |
| [unsafe-low-k](zkwasm/unsafe-low-k/) | 12 | Riduce lo spazio riservato a stack e variabili globali e omette controlli sugli intervalli dei valori. Prototipo per misurare i costi. |
| [low-k-byte-range](zkwasm/low-k-byte-range/) | 12 | Estende il profilo precedente. Controlla i valori a 8 bit e ricostruisce quelli a 16 bit da due byte controllati. Mantiene attiva l’opzione `unsafe-low-k`. |
| [low-k-checked](zkwasm/low-k-checked/) | 12 | Controlla gli intervalli dei valori e usa una rappresentazione sparsa della memoria lineare. Genera una prova per l’intera esecuzione in un solo segmento. |
| [continuation-k12](zkwasm/continuation-k12/) | 12 fisso | Prototipo che collega lo stato di segmenti successivi e genera una prova per segmento. Può riprendere una serie interrotta e verificare l’intera catena. |

**Limiti di low-k-checked.** La [memoria lineare](zkwasm/low-k-checked/crates/zkwasm/src/circuits/mod.rs#L66) deve essere inizialmente a zero ed è limitata a [8 pagine Wasm](zkwasm/low-k-checked/crates/zkwasm/src/circuits/image_table/mod.rs#L28), pari a 512 KiB. Il limite riguarda il programma. La RAM usata dal prover è misurata a parte. Aumentare K può dare più spazio alla traccia, ma lascia invariato il limite di memoria. Alcune istruzioni, tra cui [f32.add e f64.add](zkwasm/standard/crates/zkwasm/src/runtime/monitor/plugins/table/instruction.rs#L540), mancano già nel codice di tracciamento del motore standard.

**Sicurezza.** I profili `unsafe-low-k` e `low-k-byte-range` servono solo ai benchmark. La [CLI della continuation](zkwasm/continuation-k12/crates/zkwasm/src/bin/zkwasm-banked-experimental.rs) usa parametri crittografici di test e verifica le prove senza aggregarle. Nessuno di questi tre prototipi è destinato alla produzione. Le verifiche sui programmi di esempio non dimostrano l’equivalenza di `low-k-checked` con la macchina virtuale originale per qualsiasi programma.

### Come orientarsi nel motore

I collegamenti usano `low-k-checked` come esempio.

| Sorgente | Responsabilità |
|---|---|
| [crates/cli](zkwasm/low-k-checked/crates/cli/) | Comandi `setup`, `dry-run`, `prove` e `verify` |
| [crates/specs](zkwasm/low-k-checked/crates/specs/) | Definizioni delle istruzioni, degli eventi e delle tabelle condivise |
| [third-party/wasmi](zkwasm/low-k-checked/third-party/wasmi/) | Interprete che esegue il programma Wasm |
| [crates/host](zkwasm/low-k-checked/crates/host/) | Funzioni messe a disposizione del programma dall’ambiente di esecuzione |
| [crates/zkwasm/src/runtime](zkwasm/low-k-checked/crates/zkwasm/src/runtime/) | Registrazione degli eventi durante l’esecuzione |
| [crates/zkwasm/src/circuits](zkwasm/low-k-checked/crates/zkwasm/src/circuits/) | Tabelle e vincoli Halo2 usati per provare la traccia |

## Programmi WebAssembly

Il punto di ingresso è `zkmain`. I programmi leggono interi pubblici a 64 bit tramite `wasm_input` e scrivono i risultati tramite `wasm_output`. Le letture dei sensori sono dati forniti al programma. Nei benchmark sono ripetibili e non richiedono un sensore collegato.

Ogni cartella contiene il codice in `src/` e i binari Wasm in `build/`. Per i cinque programmi del confronto K12, `input.txt` conserva gli argomenti della campagna nell’ordine di lettura. Il *nonce* è un valore aggiuntivo che entra nel risultato ed è fissato a 12345 nei cinque esempi.

### Temperatura e fusione dei sensori

Le temperature sono espresse in centomillesimi di grado Celsius. Per esempio, `2345678` equivale a 23,45678 °C. Ogni programma emette **un solo intero** che combina i valori elaborati, lo stato e il nonce. La temperatura elaborata e lo stato non vengono pubblicati come campi separati.

| Sorgente | Input in ordine | Calcolo |
|---|---|---|
| [temperature-base](workloads/temperature-base/src/lib.rs) | Lettura, tipo di sensore, nonce | Classifica la lettura. Fuori da −40 a 85 °C è invalida. Nell’intervallo valido scatta un avviso a 30 °C e lo stato critico a 40 °C. |
| [temperature-preprocess](workloads/temperature-preprocess/src/lib.rs) | Lettura, correzione di calibrazione, tipo di sensore, nonce | Somma la correzione, limita il risultato all’intervallo valido e azzera i quattro bit meno significativi prima di classificare la temperatura. |
| [dual-sensor-fusion](workloads/dual-sensor-fusion/src/lib.rs) | Lettura DHT, lettura BMP, nonce | Applica correzioni di −0,025 °C e +0,015 °C e filtra le due letture. Calcola media e scarto assoluto, conserva lo stato più grave e segnala uno scarto superiore a 2 °C. |

### Calcolo aritmetico

[cpu-bound-alu](workloads/cpu-bound-alu/src/lib.rs) legge un valore iniziale, un fattore di lavoro e un nonce. Aggiorna quattro interi con somme, moltiplicazioni, rotazioni e XOR. Il ciclo principale evita accessi alla memoria lineare. Il fattore di lavoro determina il numero di iterazioni, limitato tra 1 e 128. Nella campagna vale **3**. L’output è un intero che combina i quattro valori finali.

Il nome descrive il lavoro del programma Wasm. Per stabilire se la CPU limita anche la generazione della prova servono misure del prover.

### Analisi di frequenza con FFT

La trasformata veloce di Fourier (FFT) permette di individuare la frequenza dominante dei campioni. Entrambi i programmi usano aritmetica intera e cercano il picco escludendo la componente a frequenza zero. Il *bin* è l’indice della componente nello spettro. Il *tag* è un intero che combina il risultato con i metadati.

| Sorgente | Input in ordine | Output in ordine |
|---|---|---|
| [sensor-fft-8](workloads/sensor-fft-8/src/sensor-fft-8.wat) | 8 campioni, frequenza di campionamento in mHz, tipo di sensore, nonce | Bin dominante, frequenza in mHz, potenza del picco, tag |
| [sensor-fft-dynamic](workloads/sensor-fft-dynamic/src/lib.rs) | N, poi N campioni, frequenza di campionamento in mHz, tipo di sensore, nonce | N effettivo, bin dominante, frequenza in mHz, potenza del picco, tag |

La **FFT fissa** esegue una sequenza di calcoli specializzata per 8 punti. Manca il Rust originale. Il file `.wat` è la rappresentazione testuale del [Wasm usato nella campagna](workloads/sensor-fft-8/build/sensor-fft-8.wasm).

La **FFT dinamica** accetta potenze di due da 8 a 4096. Se N è invalido, usa 8 e legge 8 campioni. Sottrae la media, riordina i campioni e calcola la trasformata per stadi su due array, uno reale e uno immaginario. Usa coefficienti a virgola fissa e dimezza i valori a ogni stadio. I cicli e gli accessi agli array contribuiscono alla lunghezza della traccia anche a N = 8. Sono disponibili due [build](workloads/sensor-fft-dynamic/build/), per lo screening e per la continuation.

Con il [segnale di esempio](workloads/sensor-fft-8/input.txt), aggiungendo N = 8 davanti agli input della versione dinamica, entrambe individuano il bin 1 a 1000 mHz (1 Hz). Le potenze restituite sono diverse e non vanno confrontate direttamente. Per lo studio al variare di N occorre usare la versione dinamica.

## Compilazione e build archiviate

Ogni profilo zkWasm ha una configurazione Cargo autonoma. Dalla cartella `sources`, per esempio, esegui

```sh
cd zkwasm/low-k-checked
cargo prover
```

L’[alias Cargo](zkwasm/low-k-checked/.cargo/config.toml) seleziona le opzioni del profilo e compila in modalità release con le dipendenze fissate in `Cargo.lock`. Serve la toolchain `nightly-2023-10-08`. Il binario è `target/release/zkwasm-cli`, oppure `target/release/zkwasm-banked-experimental` per la continuation. Alcuni test interni richiedono file Wasm di esempio esclusi dalla raccolta.

Gli [eseguibili Linux archiviati](../builds/) includono le build ARM64 per Raspberry, la variante Cortex-A76 di `low-k-checked` per Pi 5 e un eseguibile x86-64 separato. Le impronte SHA-256 identificano i [prover](../builds/build.sha256) e i [programmi Wasm](build.sha256) usati come riferimento. La ricompilazione dei sei profili dalla struttura riorganizzata resta da verificare.
