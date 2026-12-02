# Risultati

Apri il [notebook](analisi.ipynb) per leggere i grafici già calcolati. Il [riepilogo K12](tabelle/summary-totale-5-workload-k12.csv) contiene una riga per programma e Raspberry, per un totale di 15 righe.

## Come leggere il riepilogo

- `tempo_setup` è il valore fisso assegnato alla configurazione nel notebook.
- `tempo_prove` e `tempo_verify` sono le medie delle 60 ripetizioni.
- `tempo_totale` somma il setup e le due medie. Include quindi un setup completo per singola esecuzione. Tutti i tempi sono in secondi.
- `ram_peak_mb` è la media dei picchi di memoria residente durante la generazione della prova, in MB decimali.

Le [tabelle](tabelle/) includono tempi e memoria per fase. I [grafici](grafici/) sono disponibili in PNG e PDF. Le sottocartelle `precedenti` conservano le elaborazioni storiche che il notebook attuale non rigenera.

## Dati delle campagne

[Guida agli output e agli indici dei tentativi](../README.md#guida-agli-output)

I numeri raggruppano esperimenti sullo stesso tema. Ogni gruppo è suddiviso per Raspberry e può includere più serie, riprese e tentativi falliti. Gli esiti vanno letti nei file di stato e nei log di verifica. Il notebook analizza una selezione delle campagne.

| N. | Esperimento | Raspberry Pi |
|---|---|---|
| 01 | [Profili e limiti di K](outputs/Campagna%2001%20-%20Profili%20e%20limiti%20di%20K/README.md) | Zero 2 W, 3, 5 |
| 02 | [Thread e compilazione](outputs/Campagna%2002%20-%20Thread%20e%20compilazione/README.md) | 5 |
| 03 | [Sensori](outputs/Campagna%2003%20-%20Sensori/README.md) | Zero 2 W, 3, 5 |
| 04 | [Memoria del sensore singolo](outputs/Campagna%2004%20-%20Memoria%20del%20sensore%20singolo/README.md) | 5 |
| 05 | [FFT statica e CPU](outputs/Campagna%2005%20-%20FFT%20statica%20e%20CPU/README.md) | Zero 2 W, 3, 5 |
| 06 | [RAM per fase](outputs/Campagna%2006%20-%20RAM%20per%20fase/README.md) | Zero 2 W, 3, 5 |
| 07 | [Continuation K12](outputs/Campagna%2007%20-%20Continuation%20K12/README.md) | 5 |
| 08 | [RAM con swappiness 60](outputs/Campagna%2008%20-%20RAM%20con%20swappiness%2060/README.md) | Zero 2 W |
| 09 | [RAM con swappiness 1](outputs/Campagna%2009%20-%20RAM%20con%20swappiness%201/README.md) | Zero 2 W |
| 10 | [Test preliminari FFT](outputs/Campagna%2010%20-%20Test%20preliminari%20FFT/README.md) | Zero 2 W, 3, 5 |
| 11 | [FFT dinamica](outputs/Campagna%2011%20-%20FFT%20dinamica/README.md) | 3 |
| 12 | [Swap e fasi finali](outputs/Campagna%2012%20-%20Swap%20e%20fasi%20finali/README.md) | Zero 2 W |
| 13 | [Zram e swap disattivato](outputs/Campagna%2013%20-%20Zram%20e%20swap%20disattivato/README.md) | Zero 2 W |
| 14 | [Cache e letture da SD](outputs/Campagna%2014%20-%20Cache%20e%20letture%20da%20SD/README.md) | Zero 2 W |
| 15 | [Alimentazione e I-O](outputs/Campagna%2015%20-%20Alimentazione%20e%20I-O/README.md) | Zero 2 W |
| 16 | [Nuova SD senza swap](outputs/Campagna%2016%20-%20Nuova%20SD%20senza%20swap/README.md) | Zero 2 W |

I [test di riferimento](outputs/Test%20di%20riferimento/) sono separati dalle campagne Raspberry.

## Limiti dei confronti

- **07** — Per la FFT a 4096 punti, le [5740 slice e la stima di 56,7 ore](outputs/Campagna%2007%20-%20Continuation%20K12/Raspberry%20Pi%205/riepilogo/scaling-counts-and-estimates.csv) derivano dalla traccia e dal costo misurato su una FFT più piccola. La catena completa a 4096 punti non è stata verificata.
- **10–11** — Le ripetizioni con FFT statica sono escluse dallo studio al variare di N. Per la FFT dinamica senza continuation è disponibile lo [screening del Pi 3](outputs/Campagna%2011%20-%20FFT%20dinamica/Raspberry%20Pi%203/riepilogo/screening.tsv). Un dry-run riuscito da solo non dimostra che la prova rientri nel circuito. Mancano i dati locali di Compact K16 sul Pi 5 e il notebook salta quella sezione.
- **16** — Su 20 tentativi, 19 prove verificate. Il tentativo 18 è stato interrotto per memoria esaurita. I campioni delle fasi raggiunte restano disponibili.

## Ripetere l’analisi

Da `results`, in un ambiente Python dedicato, installa le [dipendenze](requirements.txt) e apri il notebook.

```sh
python -m pip install -r requirements.txt
jupyter lab analisi.ipynb
```

Esegui tutte le celle in ordine. Il notebook usa [estrai_fasi.py](estrai_fasi.py) e i file locali. Riscrive tabelle e grafici senza avviare i prover o modificare gli output.

## Provenienza

L’[indice dei file](outputs/archivio.csv.gz) associa ogni percorso originale al percorso nella nuova cartella e all’impronta SHA-256 del contenuto. I duplicati identici della stessa serie rimandano a un’unica copia. Alcuni parametri citati nei log remoti non sono disponibili in locale.

I log, gli archivi e i manifest conservano i riferimenti interni originali. Per ritrovare un file rinominato, cerca il vecchio percorso nell’indice.
