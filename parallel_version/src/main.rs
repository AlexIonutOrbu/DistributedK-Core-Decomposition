use rayon::prelude::*;
use std::cmp::min;
use std::collections::HashMap;
use std::error::Error;
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::time::Instant;

fn create_path(directory: &str, file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(directory)
        .join(file)
}
fn main() -> Result<(), Box<dyn Error>> {
    println!("Inserisci il nome del file");
    let mut path = String::new();
    io::stdin()
        .read_line(&mut path)
        .expect("errore nella lettura");
    let path = path.trim();
    let input = create_path("../grafi", path);
    let (offsets, edges, vettore_indici) = carica_grafo(input.to_str().expect("Errore percorso"))?;
    let nodi = offsets.len() - 1;
    let archi: usize = edges.len() / 2;
    println!("nodi {nodi} archi {archi}. Si procede ora al calcolo del k-core");
    // Round 0, fase di inizializzazione dove il vettore delle stime viene settato al grado
    let t_inizio = Instant::now();
    let mut round = 0;
    let est_curr: Vec<AtomicU32> = (0..nodi)
        .map(|u| {
            let grado = (offsets[u + 1] - offsets[u]) as u32;
            AtomicU32::new(grado)
        })
        .collect();
    let mut active_curr: Vec<usize> = (0..nodi).collect();
    let in_next_frontier: Vec<AtomicBool> = (0..nodi).map(|_| AtomicBool::new(false)).collect();
    let is_not_finished = AtomicBool::new(true);
    while is_not_finished.swap(false, Relaxed) {
        round += 1;
        let num_threads = rayon::current_num_threads();
        let chunk_size = (active_curr.len() / (num_threads * 4)).clamp(16, 256);
        /*println!(
            "Round {:2}: con chunk {:3} {:4} nodi attivi -> {:?}",
            round,
            chunk_size,
            active_curr.len(),
            active_curr
        );*/
        let active_next: Vec<usize> = active_curr
            .par_chunks(chunk_size)
            .flat_map(|chunk| {
                let mut local_next = Vec::new();
                for &u in chunk {
                    let coreness_attuale = est_curr[u].load(Relaxed);
                    if coreness_attuale == 0 {
                        continue;
                    };
                    let vicini_u = &edges[offsets[u]..offsets[u + 1]];
                    let coreness_calcolata = compute_index(&est_curr, vicini_u, coreness_attuale);
                    if coreness_calcolata < coreness_attuale {
                        est_curr[u].store(coreness_calcolata, Relaxed);
                        is_not_finished.store(true, Relaxed);

                        for &v in vicini_u {
                            let v_idx = v as usize;
                            if !in_next_frontier[v_idx].swap(true, Relaxed) {
                                local_next.push(v_idx);
                            }
                        }
                    }
                }
                local_next
            })
            .collect();
        active_next.par_iter().for_each(|&u| {
            in_next_frontier[u].store(false, Relaxed);
        });
        active_curr = active_next;
    }
    // Calcola il tempo trascorso
    let durata = t_inizio.elapsed();
    let secondi = durata.as_secs_f64();
    let millisecondi = secondi * 1000.0;

    println!("\nAlgoritmo completato in {round} round!");
    println!("Tempo di esecuzione: {secondi:.6} secondi ({millisecondi:.3} ms)");

    // Creazione vettore (ID-originale e coreness)
    let mut risultati: Vec<(u32, u32)> = vettore_indici
        .iter()
        .zip(est_curr.iter()) // accoppia ogni elemento del vettore indici con quello delle stime
        .map(|(&id, k)| (id, k.load(Relaxed))) // passa da riferimenti a valori
        .collect(); //inserisce tutto in un iteratore

    // Ordinamento per ID crescente (per confrontarlo con l'algoritmo in python)
    risultati.sort_unstable_by_key(|&(id, _)| id);

    // Scrittura su file
    let mut writer_risultati = BufWriter::new(File::create(create_path(
        "log",
        &format!("risultati_{path}"),
    ))?);
    // Scrittura dei risultati dell'algoritmo
    for (id_orig, k) in risultati {
        writeln!(writer_risultati, "{id_orig} {k}")?;
    }
    writer_risultati.flush()?;
    Ok(())
}
/*
   Restituisce:
       offset: di dimensione N+1 che rappresenta dove inizia e finisce ogni nodo nel vettore successivo;
       edges: contiene i vicini messi uno dietro all'altro (prima i vicini del nodo 0, poi i vicini del modo 1 e così via).
       id_originali: come vettore che associa ogni nodo il suo ID nel vettore
*/
fn carica_grafo(path: &str) -> Result<(Vec<usize>, Vec<u32>, Vec<u32>), Box<dyn Error>> {
    let mut node_map: HashMap<u32, usize> = HashMap::new(); // Associa da ogni ID reale un ID fisico contiguo nel vettore. Usata come struttura dati di appoggio
    let mut id_originali: Vec<u32> = Vec::new(); // Associa ad ogni elemento il suo ID reale, utile in fase di validazione del risultato
    let mut raw_edges: Vec<(usize, usize)> = Vec::new(); // si salva tutti gli archi letti dal file
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        // scarta le linee con formato diverso da IDPartenza IDArrivo
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        if let (Some(u_str), Some(v_str)) = (parts.next(), parts.next()) {
            let u_orig: u32 = u_str.parse()?;
            let v_orig: u32 = v_str.parse()?;

            if u_orig == v_orig {
                continue; // Scarta self-loop
            }
            let u = match node_map.get(&u_orig) {
                Some(&idx) => idx, // se è un elemento già incontrato non serve aggiornare nulla, se non eventuali vicini successivamente
                None => {
                    // se è un nodo mai visto ci salviamo l'ID originale, aggiungiamo una entry al grafo e ci salviamo l'associazione chiave-valore nella map
                    let next_id = node_map.len(); // nuovo ID
                    node_map.insert(u_orig, next_id);
                    id_originali.push(u_orig);
                    next_id
                }
            };
            let v = match node_map.get(&v_orig) {
                Some(&idx) => idx,
                None => {
                    let next_id = node_map.len();
                    node_map.insert(v_orig, next_id);
                    id_originali.push(v_orig);
                    next_id
                }
            };
            raw_edges.push((u, v)); // duplicati verranno rimossi successivamente, dato che una contains() risulterebbe inefficiente
        }
    }
    for edge in raw_edges.iter_mut() {
        if edge.0 > edge.1 {
            std::mem::swap(&mut edge.0, &mut edge.1);
        }
    }
    // 2. Ordina e rimuove i duplicati
    raw_edges.sort_unstable();
    raw_edges.dedup();

    let n = node_map.len(); //numero di nodi
    // Costruzione formato (offset,edges). Per prima cosa necessario calcolare il grado dei nodi
    let mut degrees = vec![0usize; n];
    for &(u, v) in &raw_edges {
        degrees[u] += 1;
        degrees[v] += 1;
    }
    let mut offsets = vec![0usize; n + 1];
    for i in 0..n {
        offsets[i + 1] = offsets[i] + degrees[i]; // così offset[0]..offset[1] conterrà i vicini del nodo 0
    }
    let mut edges = vec![0u32; offsets[n]];
    let mut cursor = offsets.clone();
    for (u, v) in raw_edges {
        edges[cursor[u]] = v as u32;
        cursor[u] += 1;
        edges[cursor[v]] = u as u32;
        cursor[v] += 1;
    }
    Ok((offsets, edges, id_originali))
}
fn compute_index(stime_altri_nodi: &[AtomicU32], vicini: &[u32], coreness_stimata: u32) -> u32 {
    let mut count = vec![0u32; (coreness_stimata + 1) as usize];
    for nodo in vicini {
        let j = min(
            coreness_stimata,
            stime_altri_nodi[*nodo as usize].load(Relaxed),
            /*
            per quanto sia vero che alcuni thread potrebbero aver modificato il valore di coreness di uno dei vicini nel momento in cui lo fa questo garantirebbe
            anche che il nodo corrente sicuramente sarà nella prossima frontiera (in cui lavorerà con i valori aggiornati). Nel caso migliore possibile riesce ad
            accelerare la propria convergenza sfruttando un valore che avrebbe dovuto vedere al round successivo. Nel caso peggiore verrà comunque corretto alla prossima
            iterazione)
            */
        ) as usize;
        count[j] += 1;
    }
    for i in (2..=coreness_stimata).rev() {
        count[(i - 1) as usize] += count[i as usize];
    }
    let mut i = coreness_stimata;
    while i > 1 && count[i as usize] < i {
        i -= 1;
    }
    i
}
