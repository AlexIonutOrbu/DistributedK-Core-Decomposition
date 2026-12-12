use std::{
    collections::{BTreeMap, HashSet},
    error::Error,
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, Write},
    path::Path,
};

use crate::host::Host;
#[derive(Default)]
struct DatiRound {
    per_host: BTreeMap<usize, usize>,
    coppie: HashSet<(usize, usize)>,
}
/*
    Ritorna la coppia (n_stime, n_pacchetti) dove le stime sono il
    numero di stime scambiate mentre i pacchetti i numero di messaggi inviati tra gli host,
    vengono quindi raccolte quante stime produce quell'host e a quanti host deve inviarli
*/
pub fn network_simulation(hosts: &mut [Host]) -> (usize, usize) {
    let n = hosts.len();
    let (mut estimates, mut packets) = (0, 0);
    for src in 0..n {
        for dest in 0..n {
            // Estrae per ogni host (src) ogni outbox di destinazione (dest)
            let msgs = hosts[src].take_outbox(dest);
            if !msgs.is_empty() {
                packets += 1; // invio 1 messaggio all'host
                estimates += msgs.len(); // Questo messaggio ha msgs.len() stime
                hosts[dest].deliver(msgs); // aggiorna la inbox
            }
        }
    }
    (estimates, packets)
}
// Funzioni di debugging
pub fn write_log(
    w: &mut impl Write,
    round: usize,
    hosts: &[Host],
    original_ids: &[u32],
) -> io::Result<()> {
    writeln!(w, "Inizio round {round}")?;
    for h in hosts {
        for (i, msg) in h.get_outbox().iter().enumerate() {
            for &(node, estimate) in msg {
                writeln!(
                    w,
                    "{},{},{},{}",
                    h.id(),
                    i,
                    original_ids[node as usize],
                    estimate
                )?;
            }
        }
    }
    Ok(())
}
pub fn parse_csv(input: &Path, output: &Path) -> Result<(), Box<dyn Error>> {
    let reader = BufReader::new(File::open(input)?);
    let mut rounds: BTreeMap<usize, DatiRound> = BTreeMap::new();
    let mut corrente: Option<usize> = None;
    let mut max_host = 0;

    // Lettura del file di log
    for line in reader.lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() || line.starts_with("src") {
            continue; // riga vuota o intestazione
        }
        if let Some(r) = line.strip_prefix("Inizio round") {
            let r: usize = r.trim().parse()?;
            rounds.entry(r).or_default(); // Crea il round
            corrente = Some(r); // ricorda il round attuale
            continue;
        }
        let r = corrente.ok_or("messaggio prima di 'Inizio round'")?;
        let mut campi = line.split(',');
        let src: usize = campi.next().ok_or("riga malformata")?.parse()?; //estrea l'host che inviato il messaggio
        let dest: usize = campi.next().ok_or("riga malformata")?.parse()?; //estrae l'host che lo riceve
        max_host = max_host.max(src).max(dest); // si salva l'ID-max per sapere quanti saranno gli host alla fine

        let dati = rounds.get_mut(&r).unwrap(); // prende i dati del round corrente
        *dati.per_host.entry(src).or_insert(0) += 1; // Conta una stima in più inviata da src
        dati.coppie.insert((src, dest)); // registra la coppia src,dest (essendo un hashSet non ci saranno duplicati quindi alla fine ci saranno i pacchetti  invati)
    }

    // Scrittura riepilogo
    let num_hosts = max_host + 1;
    let mut w = BufWriter::new(File::create(output)?);

    // Creazione prima riga di intestazione
    write!(w, "round,stime,pacchetti,host_mittenti")?;
    for h in 0..num_hosts {
        write!(w, ",host_{h}")?;
    }
    writeln!(w)?;

    // Una riga per round nel file di riepilogo
    let mut tot_stime_per_host = vec![0usize; num_hosts];
    let mut tot_pacchetti_per_host = vec![0usize; num_hosts];
    for (r, dati) in &rounds {
        let stime: usize = dati.per_host.values().sum(); // somme delle stime di tutti gli host per quel round
        let pacchetti = dati.coppie.len(); // quantità di pacchett inviati per quel round
        write!(w, "{r},{stime},{pacchetti},{}", dati.per_host.len())?;
        for h in 0..num_hosts {
            // Per ogni host scrive quante stime ha inviato quel round
            let n = dati.per_host.get(&h).copied().unwrap_or(0);
            tot_stime_per_host[h] += n;
            write!(w, ",{n}")?;
        }
        writeln!(w)?;
        for &(src, _dest) in &dati.coppie {
            tot_pacchetti_per_host[src] += 1; // un pacchetto in più inviato da src
        }
    }

    // Stime inviate da ogni host
    write!(w, "STIME_PER_HOST,,,")?;
    for n in &tot_stime_per_host {
        write!(w, ",{n}")?;
    }
    writeln!(w)?;

    // Pacchetti inviati da ogni host
    write!(w, "PACCHETTI_PER_HOST,,,")?;
    for n in &tot_pacchetti_per_host {
        write!(w, ",{n}")?;
    }
    writeln!(w)?;

    w.flush()?;
    Ok(())
}
