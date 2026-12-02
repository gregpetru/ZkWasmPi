# zkWasm su Raspberry Pi

**Quanto tempo e quanta memoria servono a un Raspberry Pi per dimostrare di aver eseguito un calcolo sui dati di un sensore?**

Abbiamo studiato questa domanda su Raspberry Pi Zero 2 W, Pi 3 e Pi 5. Con zkWasm il dispositivo esegue un programma WebAssembly e genera una prova crittografica che chi riceve il risultato può verificare. Il repository raccoglie il codice usato per gli esperimenti, le misure dei tre dispositivi e un notebook per riprodurre l’analisi.

[Notebook](results/analisi.ipynb) · [Riepilogo K12](results/tabelle/summary-totale-5-workload-k12.csv) · [Sorgenti](sources/README.md) · [Guida agli output](#guida-agli-output)

## Perché abbiamo fatto questi esperimenti

Un sensore può inviare un valore già filtrato o la frequenza dominante di un segnale. Chi lo riceve può voler controllare che il dispositivo abbia applicato il calcolo previsto agli input dichiarati. La prova riguarda quel calcolo. L’autenticità della lettura fisica resta una questione separata.

Per capire se è pratico generare la prova sul dispositivo stesso, abbiamo misurato il costo della preparazione del circuito (`setup`), della generazione della prova (`prove`) e della verifica (`verify`). Abbiamo poi studiato due limiti emersi durante i test.

- **Capacità del circuito.** In Halo2 il parametro K determina un dominio di 2ᵏ righe. La parte utilizzabile dipende dal circuito. Anche con RAM libera, una traccia di esecuzione può superare la capacità di una singola prova. Abbiamo usato la FFT a dimensione variabile per esplorare questo limite.
- **Variabilità dei tempi.** Sul Pi Zero alcune fasi della prova rallentavano anche a parità di programma e input. Abbiamo raccolto misure di memoria, swap, letture da SD, temperatura e frequenza della CPU per confrontare le possibili cause.

## Confronto principale

Abbiamo usato `low-k-checked` a K12, la configurazione comune ai tre Raspberry. I cinque programmi elaborano una lettura di temperatura, preelaborano dati di temperatura, combinano due sensori, calcolano una FFT fissa a 8 punti o eseguono operazioni aritmetiche e logiche. Per ciascun programma abbiamo mantenuto gli stessi input sui tre dispositivi.

Le campagne 03 e 05 comprendono **900 prove K12 verificate**. Sono 60 ripetizioni per ciascuna delle 15 combinazioni di programma e dispositivo.

| Raspberry Pi | Generazione della prova (s) | Picco di RAM durante la generazione (MB) |
|---|---:|---:|
| Zero 2 W | 78,62–82,36 | 292,88–293,77 |
| 3 | 55,07–55,12 | 302,19–302,51 |
| 5 | 19,16–19,22 | 301,17–301,62 |

Ogni intervallo va dalla più bassa alla più alta delle cinque medie per programma. A K12, su Pi 3 e Pi 5, il tempo medio di generazione cambia di meno di un decimo di secondo passando da un programma all’altro. Tra dispositivi cambia di decine di secondi.

Il [CSV riepilogativo](results/tabelle/summary-totale-5-workload-k12.csv) riporta anche setup, verifica e tempo totale. Il totale somma un setup fisso per configurazione ai tempi medi di generazione e verifica. Per vedere quanto variano le singole prove, consulta il [dettaglio delle sei fasi](results/tabelle/proof-phase-runs-k12.csv).

## Cosa contiene il repository

| Percorso | Contenuto |
|---|---|
| [sources/zkwasm](sources/zkwasm/) | Progetti Rust e configurazioni dei sei profili di zkWasm |
| [sources/workloads](sources/workloads/) | I cinque programmi del confronto e la FFT dinamica da 8 a 4096 punti |
| [builds](builds/) | Eseguibili Linux di zkWasm e impronte SHA-256 |
| [results](results/README.md) | Notebook, tabelle CSV, grafici e istruzioni per ripetere l’analisi |
| [results/outputs](#guida-agli-output) | Dati originali organizzati in 16 gruppi di esperimenti, con log, misure ed esiti dei tentativi |

Per consultare i risultati basta aprire il [notebook](results/analisi.ipynb) con i grafici già salvati. Se lo riesegui, lo script [estrai_fasi.py](results/estrai_fasi.py) ricostruisce i tempi delle sei fasi di `prove` dai log K12. L’analisi usa i file locali e non avvia nuove prove sui Raspberry.

### Scaricare i file gestiti con Git LFS

Il notebook e le tabelle sono consultabili senza Git LFS. Solo due file lo richiedono, l’eseguibile Linux x86-64 e la registrazione `perf.data` del Pi 5 nella campagna 02. Se nella copia locale trovi solo i puntatori, installa [Git LFS](https://git-lfs.com/) e dalla radice del repository esegui

```sh
git lfs install --local
git lfs pull
```

## Limiti dello studio

- **Istruzioni Wasm.** Il [motore zkWasm archiviato](sources/zkwasm/low-k-checked/crates/zkwasm/src/runtime/monitor/plugins/table/instruction.rs#L540) non implementa tutte le istruzioni nella costruzione della traccia per la prova. Per esempio, mancano le somme in virgola mobile `f32.add` e `f64.add` anche nel profilo standard.
- **Vincoli di `low-k-checked`.** Il profilo delle campagne richiede [memoria lineare inizialmente a zero](sources/zkwasm/low-k-checked/crates/zkwasm/src/circuits/mod.rs#L66), con un [massimo di 8 pagine Wasm](sources/zkwasm/low-k-checked/crates/zkwasm/src/circuits/image_table/mod.rs#L28) (512 KiB). La traccia deve rientrare in [un solo segmento](sources/zkwasm/low-k-checked/crates/zkwasm/src/loader/slice.rs#L65). Aumentare K può dare più spazio alla traccia, ma lascia invariati i vincoli di memoria e le istruzioni implementate. I test non dimostrano l’equivalenza con la macchina virtuale originale per programmi arbitrari.
- La FFT statica e quella dinamica sono due programmi diversi anche a 8 punti. Per la versione statica sono disponibili il Wasm della campagna e la sua rappresentazione testuale. Manca il sorgente Rust originale.
- Il prototipo di *continuation* suddivide l’esecuzione in segmenti con prove collegate. Sul Pi 5 abbiamo verificato la catena per 8 punti. Per 4096 punti la traccia conta 5.740 segmenti e il costo stimato è di 56,7 ore. La catena completa a 4096 punti non è stata verificata.
- Le campagne includono anche altri K e profili. La disponibilità dei log varia tra dispositivi. Il [README dei risultati](results/README.md) documenta i dati mancanti e le esclusioni.

## Guida agli output

Scegli la campagna, poi il Raspberry e, se presente, la serie. L’indice di ogni campagna porta direttamente alle misure e ai log.

| Campagna | Raspberry Pi |
|---|---|
| [Campagna 01 - Profili e limiti di K](results/outputs/Campagna%2001%20-%20Profili%20e%20limiti%20di%20K/README.md) | 3, 5, Zero 2 W |
| [Campagna 02 - Thread e compilazione](results/outputs/Campagna%2002%20-%20Thread%20e%20compilazione/README.md) | 5 |
| [Campagna 03 - Sensori](results/outputs/Campagna%2003%20-%20Sensori/README.md) | 3, 5, Zero 2 W |
| [Campagna 04 - Memoria del sensore singolo](results/outputs/Campagna%2004%20-%20Memoria%20del%20sensore%20singolo/README.md) | 5 |
| [Campagna 05 - FFT statica e CPU](results/outputs/Campagna%2005%20-%20FFT%20statica%20e%20CPU/README.md) | 3, 5, Zero 2 W |
| [Campagna 06 - RAM per fase](results/outputs/Campagna%2006%20-%20RAM%20per%20fase/README.md) | 3, 5, Zero 2 W |
| [Campagna 07 - Continuation K12](results/outputs/Campagna%2007%20-%20Continuation%20K12/README.md) | 5 |
| [Campagna 08 - RAM con swappiness 60](results/outputs/Campagna%2008%20-%20RAM%20con%20swappiness%2060/README.md) | Zero 2 W |
| [Campagna 09 - RAM con swappiness 1](results/outputs/Campagna%2009%20-%20RAM%20con%20swappiness%201/README.md) | Zero 2 W |
| [Campagna 10 - Test preliminari FFT](results/outputs/Campagna%2010%20-%20Test%20preliminari%20FFT/README.md) | 3, 5, Zero 2 W |
| [Campagna 11 - FFT dinamica](results/outputs/Campagna%2011%20-%20FFT%20dinamica/README.md) | 3 |
| [Campagna 12 - Swap e fasi finali](results/outputs/Campagna%2012%20-%20Swap%20e%20fasi%20finali/README.md) | Zero 2 W |
| [Campagna 13 - Zram e swap disattivato](results/outputs/Campagna%2013%20-%20Zram%20e%20swap%20disattivato/README.md) | Zero 2 W |
| [Campagna 14 - Cache e letture da SD](results/outputs/Campagna%2014%20-%20Cache%20e%20letture%20da%20SD/README.md) | Zero 2 W |
| [Campagna 15 - Alimentazione e I-O](results/outputs/Campagna%2015%20-%20Alimentazione%20e%20I-O/README.md) | Zero 2 W |
| [Campagna 16 - Nuova SD senza swap](results/outputs/Campagna%2016%20-%20Nuova%20SD%20senza%20swap/README.md) | Zero 2 W |

### Dove cercare

| Cartella | Contenuto |
|---|---|
| `riepilogo` | Tabelle della serie, screening e riepiloghi parziali identificati a parte |
| `controllo` | Stato, ambiente, registri e script della serie |
| `configurazioni` | Programma o profilo, K ed eventuali thread o modalità di swap |
| `setup` | Log e parametri al livello a cui sono stati raccolti, dalla serie al singolo tentativo |
| `prova-001/tentativo-1` | Log e tempi di generazione e verifica. Lo stato complessivo della prova, quando presente, è un livello sopra |
| `profilo`, `sistema`, `artefatti` | Campioni per fase, attività del sistema e file crittografici dello stesso tentativo |
| `archivi` | Download originali compressi. Possono contenere copie dei dati già estratti |

Le cartelle compaiono solo quando ci sono dati. Nelle campagne FFT la dimensione nominale segue K, per esempio `n-0008`. Dry-run, test di capacità e prove preliminari hanno cartelle proprie. Per la continuation le tracce sono separate dalle fasi `prove` e `verify`.

### Cosa conta come verifica

L’indice dei tentativi elenca le cartelle delle prove numerate, comprese le riprese. I percorsi partono dalla campagna. La colonna `riscontro_verify_log` cerca il messaggio `Verification succeeded!` in `verify.log`. Un log assente o privo del messaggio lascia l’esito aperto. Controlla anche lo stato della prova e il riepilogo della serie.

L’indice esclude dry-run, test di capacità, prove preliminari e test della continuation. In assenza di una numerazione nei dati originali, `prova-001` o `tentativo-1` identificano l’unica esecuzione archiviata. `tentativo-ripresa` conserva la distinzione originale senza presumere quanti tentativi precedenti siano avvenuti.

### Provenienza

[Archivio dei percorsi e delle impronte SHA-256](results/outputs/archivio.csv.gz) · [Test di riferimento separati](results/outputs/Test%20di%20riferimento/) · [Risultati e notebook](results/README.md)

`origine` è relativo alla raccolta di partenza. `percorso` e `percorso_precedente` sono relativi alla radice del progetto. Log, manifest e dati crittografici mantengono i riferimenti interni originali. Gli indici di navigazione sono elaborazioni locali.
