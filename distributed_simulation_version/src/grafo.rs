use std::{
    collections::HashMap,
    error::Error,
    fs::File,
    io::{BufRead, BufReader},
};

/*
   Restituisce:
       offset: di dimensione N+1 che rappresenta dove inizia e finisce ogni nodo nel vettore successivo;
       edges: contiene i vicini messi uno dietro all'altro (prima i vicini del nodo 0, poi i vicini del modo 1 e così via).
       id_originali: come vettore che associa ogni nodo il suo ID nel vettore
*/
pub fn carica_grafo(path: &str) -> Result<(Vec<usize>, Vec<u32>, Vec<u32>), Box<dyn Error>> {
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
