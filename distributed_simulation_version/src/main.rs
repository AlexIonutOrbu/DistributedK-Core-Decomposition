mod grafo;
mod host;
mod rete;
use rayon::prelude::*;
use std::{
    error::Error,
    fs::File,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use grafo::carica_grafo;
use host::Host;
use rete::{network_simulation, parse_csv, write_log};

fn create_path(directory: &str, file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(directory)
        .join(file)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();

    let num_hosts = match args.iter().position(|a| a == "-h") {
        Some(i) => args
            .get(i + 1)
            .ok_or("manca il valore dopo -h")?
            .parse::<usize>()
            .map_err(|_| "il valore di -h deve essere un intero positivo")?,
        None => rayon::current_num_threads(),
    };
    if num_hosts == 0 {
        return Err("il numero di host deve essere almeno 1".into());
    }
    let policy = match args.iter().position(|a| a == "-p") {
        Some(i) => args
            .get(i + 1)
            .ok_or("manca il valore dopo -p")?
            .parse::<usize>()
            .map_err(|_| "il valore di -p deve essere un intero positivo")?,
        None => 0,
    };
    if policy != 1 && policy != 2 {
        return Err("-p deve essere 1 (modulo) o 2 (bfs)".into());
    }
    // Raccolta input e creazione grafo
    println!("Inserisci il nome del file");
    let mut path = String::new();
    io::stdin()
        .read_line(&mut path)
        .expect("errore nella lettura");
    let path = path.trim();
    let input = create_path("../grafi", path);
    let (offsets, edges, index_vector) = carica_grafo(input.to_str().expect("Errore percorso"))?;
    let total_nodes = offsets.len() - 1;
    let total_edges = edges.len() / 2;
    let log = std::env::args().any(|a| a == "--log"); // effettua le operazioni di log solo se l'algoritmo viene lanciato con --log
    println!(
        "nodi {total_nodes} archi {total_edges}. Si procede ora al calcolo del k-core sfruttando {num_hosts} hosts"
    );
    // File per i log
    let tag = format!(
        "{}_h{}p_{}",
        path.trim_end_matches(".txt"),
        num_hosts,
        if policy == 1 { "Modulo" } else { "BFS" }
    ); // rimuove .txt dal nome del grafo e aggiunge il numero di host usati per questo test
    let log_path = create_path("log", &format!("messaggi_{tag}.csv"));
    let riep_path = create_path("log", &format!("riepilogo_{tag}.csv"));
    let mut log = if log {
        let mut w = BufWriter::new(File::create(&log_path)?);
        writeln!(w, "src,dest,nodo,stima")?;
        Some(w)
    } else {
        None
    };
    let mut t_rounds = Duration::ZERO;
    let mut t_network = Duration::ZERO;
    // Round 0, fase di inizializzazione
    let t = Instant::now();
    let mut hosts = if policy == 1 {
        Host::create_modulo(num_hosts, &offsets, &edges)
    } else if policy == 2 {
        Host::create_BFS(num_hosts, &offsets, &edges)
    } else {
        Host::create_modulo(num_hosts, &offsets, &edges)
    };
    // Il grafo originale non serve più in quanto ogni nodo ha ora il proprio sottografo da gestire localmente
    drop(offsets);
    drop(edges);
    // Round 0
    hosts.par_iter_mut().for_each(|host| {
        host.improve_estimates();
        host.init_send();
    });
    let t_round0 = t.elapsed();
    // Scrittura log e aggiornamento rete del round 0
    let mut round = 0;
    if let Some(w) = log.as_mut() {
        write_log(w, round, &hosts, &index_vector)?; // eseguito prima della simulazione della rete in quanto essa modifica lo stato degli host per prepararli al round successivo
    }
    let t = Instant::now();
    let (mut total_estimates, mut total_packets) = network_simulation(&mut hosts);
    t_network += t.elapsed();
    // Eseguzione dei round successivi al primo
    loop {
        let t = Instant::now();
        // Esecuzione della routine su ogni host (core)
        let any_changed = hosts
            .par_iter_mut()
            .map(|h| {
                h.receive(); // aggiorna le proprie stime consumando la inbox aggiornata dalla network_simulation
                let c = h.improve_estimates();
                h.prepare_send();
                c
            })
            .reduce(|| false, |a, b| a || b);
        t_rounds += t.elapsed();
        round += 1;
        if !any_changed {
            break; // nessuna stima è cambiata, questo implica che sono state raggiunte le condizioni di terminazione
        }

        if let Some(w) = log.as_mut() {
            write_log(w, round, &hosts, &index_vector)?; // eseguito prima della simulazione della rete in quanto essa modifica lo stato degli host per prepararli al round successivo
        }
        let t = Instant::now();
        let (s, p) = network_simulation(&mut hosts);
        t_network += t.elapsed();
        total_estimates += s;
        total_packets += p;
    }
    println!(
        "algoritmo completato in {round} rounds: {total_estimates} stime inviate in {total_packets} pacchetti"
    );
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    println!("Round 0:           {:.3} ms", ms(t_round0));
    println!("Round successivi:  {:.3} ms", ms(t_rounds));
    println!("Rete:              {:.3} ms", ms(t_network));
    println!(
        "Totale:            {:.3} ms",
        ms(t_round0 + t_rounds + t_network)
    );
    // Creazione vettore (ID-originale e coreness)
    let mut risultati: Vec<(u32, u32)> = hosts
        .iter()
        .flat_map(|h| h.get_estimates())
        .map(|(g, k)| (index_vector[g as usize], k))
        .collect();
    risultati.sort_unstable_by_key(|&(id, _)| id); // il sorting serve per confrontare i file risultato con quelli dello script python
    let mut writer_risultati = BufWriter::new(File::create(create_path(
        "log",
        &format!("risultati_{tag}.txt"),
    ))?);
    // Scrittura dei risultati dell'algoritmo
    for (id_orig, k) in risultati {
        writeln!(writer_risultati, "{id_orig} {k}")?;
    }
    writer_risultati.flush()?;
    // Scrittura recap log
    if let Some(mut w) = log {
        w.flush()?;
        drop(w); // chiude il file prima di rileggerlo
        parse_csv(&log_path, &riep_path)?;
        println!("Log scritti in log/ (messaggi_{tag}.csv, riepilogo_{tag}.csv)");
    }
    Ok(())
}
