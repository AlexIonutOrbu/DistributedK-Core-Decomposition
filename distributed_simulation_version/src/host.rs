use std::{cmp::min, collections::VecDeque};
use rayon::prelude::*;
/*
    Le informazioni che l'host riceve dal thread distributore, nello specifico prevede:
    I nodi totali del grafo
    La lista dei nodi che l'host gestisce: nodes
    Il CSR del sottografo locale: offsets e edges
    L'host che gestisce ogni edge: edge_host (per sapere a quale host inviare i messaggi)
*/
pub struct SubGraph {
    pub num_nodes: usize,
    pub nodes: Vec<u32>,
    pub offsets: Vec<usize>,
    pub edges: Vec<u32>,
    pub edges_host: Vec<u32>,
}
pub struct Host {
    id: usize, // ID dell'host
    nodes: Vec<u32>, // lista nodi owned
    offsets: Vec<usize>, // CSR locale
    edges: Vec<u32>, // CSR locale
    local_index: Vec<u32>, // tabella di traduzione indice globale -> indice locale sia per owned che per ghost
    //TODO
    /*
        Valutare la differenza di impatto prestazionale utilizzando mappe al posto di Vec<u32> per local_index. Questo perché
        local_index avrà dimensione "numero di nodi del grafo" solo per poter accedere a "owned" + "ghost" nodi (il resto sono buchi di dimensione
        u32::Max). Quindi per grafi particolarmente grandi vi è il rischio di occupare un sacco di memoria (in quanto è l'unico vettore la cui dimensione 
        dipende dal grafo globale e non dal sottografo locale).
        Usare una Map permetterebbe un risparmio della memoria ma introdurrebbe un costo durante ogni comunicazione (si perderebbe la conversione istantanea
        da indice globale->locale che si usa quando si ricevono le nuove stime introducendo il costo del calcolo dell'hash). E' quindi importante
        valutare sperimentalmente l'impatto dell'uso di varie Map contro l'uso dei vettori per scegliere quale usare nella versione finale
    */
    ghost_host: Vec<u32>, // per ogni ghost associa l'host a cui inviare la notifica
    ghost_owned: Vec<Vec<u32>>, // per ogni ghost associa la lista di nodi owned da riattivare in caso di notifica 
    // stato dell'algoritmo
    est: Vec<u32>,
    active: Vec<u32>, 
    in_frontier: Vec<bool>, // di supporto, per non fare ogni volta active.contains() e ottenere quella informazione istantaneamente
    changed: Vec<bool>, // di supporto, per non fare ogni volta changed_list.contains() e ottenere quella informazione istantaneamente
    changed_list: Vec<u32>,
    // comunicazione
    outbox: Vec<Vec<(u32, u32)>>,
    inbox: Vec<(u32, u32)>,
    notified: Vec<bool>,
}
impl Host {
    pub fn id(&self) -> usize {
        self.id
    }
    pub fn get_estimates(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.nodes.iter().enumerate().map(|(i, &g)| (g, self.est[i]))
    }
    pub fn get_outbox(&self) -> &[Vec<(u32, u32)>] {
        &self.outbox
    }
    pub fn take_outbox(&mut self, dest: usize) -> Vec<(u32, u32)> {
        std::mem::take(&mut self.outbox[dest])
    }
    pub fn deliver(&mut self, msgs: Vec<(u32, u32)>) {
        self.inbox.extend(msgs);
    }
    pub fn new(host_id: usize, num_hosts: usize, sub_graph: SubGraph) -> Self {
        let SubGraph {
            num_nodes,
            nodes,
            offsets,
            mut edges,
            edges_host,
        } = sub_graph;
        let n_owned = nodes.len();
        let mut local_index = vec![u32::MAX; num_nodes]; // vettore indici del CSR
        /*
            Primo layer di traduzione: sia i nodi gestiti dall'host (owned) che quelli presenti nel CSR ma gestiti da altri host (ghost) devono essere 
            contigui per poter lavorare con un vettore delle stime (est). Questa traduzione da indici globali (ad esempio owned 1-2 e ghost 3-4)
            in locali (owned 0-1 e ghost 2-3) saranno salvate in local_index
            E' immediata la traduzione degli owned, per i ghost la effettuiamo mentre si analizza il CSR
        */ 
        for (i,&v) in nodes.iter().enumerate(){
            local_index[v as usize] = i as u32; // indice globale owned -> indice locale da 0-nodes.len()
        };
        let mut ghost_host = Vec::new(); // per ogni ghost questo sarà l'host a cui inviare il messaggio
        let mut ghost_owned = Vec::new();
        // Lettura del sottografo locale usando gli indici locali:
        for u_idx in 0..n_owned{
             for k in offsets[u_idx]..offsets[u_idx + 1] {
                let v = edges[k] as usize; // nodo del CSR con indice globale
                if local_index[v] == u32::MAX {
                    // Prima volta che si legge quel ghost (gli owned sono già stati fatti prima del ciclo), si effettua l'aggiornamento
                    local_index[v] = (n_owned + ghost_host.len()) as u32; // i primi n_owned riservati agli owned, ogni host riceve qui il suo indice
                    ghost_host.push(edges_host[k]); // per comunicare con il ghost i-esima questo è l'host a cui inviare messaggi
                    ghost_owned.push(Vec::new()); // in questa lista verrano inseriti i nodi owned che dovranno essere riattivati se viene ricevuta una stima nuova da questo ghost
                }
                if local_index[v] as usize >=n_owned{
                    // Se è un ghost significa che il nodo u_idx è un suo vicini e quindi va aggiunto a ghost_owned
                    ghost_owned[local_index[v] as usize-n_owned].push(u_idx as u32);
                }
                edges[k] = local_index[v]; // sostituisce l'indice globale con l'indice locale
             }
        }
        // stime iniziali: owned = grado (dal CSR locale), ghost = +inf (u32::MAX)
        let mut est = vec![u32::MAX; n_owned + ghost_host.len()];
        for i in 0..n_owned {
            est[i] = (offsets[i + 1] - offsets[i]) as u32;
        }

        Host { 
            id: host_id, 
            nodes, 
            offsets, 
            edges, 
            local_index, 
            ghost_host, 
            ghost_owned, 
            est, 
            active: (0..n_owned as u32).collect(), 
            in_frontier: vec![true; n_owned], 
            changed: vec![false; n_owned], 
            changed_list: Vec::new(), 
            outbox: vec![Vec::new(); num_hosts], 
            inbox: Vec::new(), 
            notified: vec![false; num_hosts],
        }
    }
    // Calcolo della stima della coreness di un nodo u
    fn compute_index(&self, u:usize) -> u32{
        let neighbours= &self.edges[self.offsets[u]..self.offsets[u+1]];
        let coreness = self.est[u];
        let mut count = vec![0u32;(coreness+1) as usize];
        for &v in neighbours {
            let j = min(coreness, self.est[v as usize]) as usize;
            count[j]+=1;
        }
        for i in (2..=coreness).rev(){
            count[(i-1) as usize]+= count[i as usize];
        }
        let mut i = coreness;
        while i>1 && count[i as usize]<i {
            i-=1;
        }
        i
    }
    // Routine eseguita dall'host ad ogni round per calcolare le nuove stime, nel caso almeno 1 stima cambi restituisce true
    pub fn improve_estimates(&mut self) -> bool {
        let n_owned = self.nodes.len();
        let mut changed = false;
        while !self.active.is_empty() {
            let current = std::mem::take(&mut self.active); // itera su current, lasciando active in [] (verrà ri-popolato durante l'iterazione)
            for &node in &current {
                let node = node as usize;
                self.in_frontier[node as usize] = false; // Il nodo viene rimosso dalla frontiera
                let coreness = self.compute_index(node as usize);
                if coreness<self.est[node]{
                    self.est[node] = coreness;
                    changed=true;
                    if !self.changed[node] {
                        self.changed[node]=true;
                        self.changed_list.push(node as u32);
                    }
                    for neighbour_index in self.offsets[node]..self.offsets[node+1] {
                        let neighbour = self.edges[neighbour_index] as usize;
                        if neighbour<n_owned && !self.in_frontier[neighbour] {
                            // se tra i vicini del nodo che ha cambiato stima ne è presente uno che è gestito dall'host e non è in active lo inseriamo
                            self.in_frontier[neighbour]=true;
                            self.active.push(neighbour as u32);
                        }
                    }
                }
            }
            
        }
        changed
    }
    // Sulla base dei nodi che sono in changed_list prepara le outbox
    pub fn prepare_send(&mut self){
        let n_owned = self.nodes.len();
        for idx in 0..self.changed_list.len() {
            let node = self.changed_list[idx] as usize;
            self.changed[node]=false;
            let new_estimate = self.est[node];
            self.notified.fill(false); // resetta a false il valore dei notified
            for neighbour_index in self.offsets[node]..self.offsets[node+1]{
                let neighbour = self.edges[neighbour_index] as usize;
                if neighbour< n_owned {
                    continue; // non ho da inviare nuove stime per i vicini locali
                }
                if new_estimate<self.est[neighbour]{
                    // invia la stima solo se può essere utile all'host (un cambiamento da 10->9 non interessa ad un nodo la cui coreness stimata è 5)
                    let host = self.ghost_host[neighbour-n_owned] as usize;
                    if !self.notified[host]{
                        self.notified[host] = true; // evita di inviare più volte la stessa stima
                        self.outbox[host].push((self.nodes[node],new_estimate));
                    }
                }
            }
        }
        self.changed_list.clear();
    }
    // prepare_send del round 0, dove vengono inseriti tutti i nodi in changed_list
    pub fn init_send(&mut self){
        for u in 0..self.nodes.len(){
            if !self.changed[u]{
                self.changed[u]=true;
                self.changed_list.push(u as u32);
            }
        }
        self.prepare_send();
    }
    // Consuma la inbox aggiornando i valori ricevuti dai ghost nodes e riattiva i nodi che dipendono da essi
    pub fn receive(&mut self){
        let n_owned = self.nodes.len();
        for (global_index, estimate) in self.inbox.drain(..){
            let local_index = self.local_index[global_index as usize] as usize;
            if estimate< self.est[local_index]{
                self.est[local_index] = estimate; // nuova stima ottenuta
                for &owned in &self.ghost_owned[local_index-n_owned] {
                    if !self.in_frontier[owned as usize] {
                        self.in_frontier[owned as usize] = true;
                        self.active.push(owned);
                    }
                }
            }
        }
    }

    /*
        Funzioni per la creazione di vari Host partizionati secondo le politiche selezionate. Queste funzioni, sostanzialmente, associeranno ad ogni
        nodo il corretto host (vettore owner) e richiameranno la funzione build_hosts che restituiranno la lista degli host
            create_modulo: applica la politica di partizionamento standard, ogni nodo andrà all'host id_nodo%num_hosts
            create_BFS: applica la politica di partizionamento tramite visita BFS
    */
    
    pub fn create_modulo(num_hosts: usize, offsets: &[usize], edges: &[u32]) -> Vec<Host>{
        let nodes = offsets.len()-1;
        let owner: Vec<u32> = (0..nodes).map(|node_id| (node_id%num_hosts) as u32).collect();
        Self::build_hosts(num_hosts, &owner, offsets, edges)
    }
    
    pub fn create_bfs(num_hosts: usize, offsets: &[usize], edges: &[u32]) -> Vec<Host> {
        let nodes = offsets.len()-1;
        let order = Self::bfs_order(offsets, edges); // ordine della visita bfs
        let block_size = nodes.div_ceil(num_hosts); // dimensione del blocco di ogni host
        let mut owner = vec![0u32; nodes];
        for (pos, &v) in order.iter().enumerate() {
            owner[v as usize] = (pos / block_size) as u32; // Assegna ogni "block_size" ad un host diverso (i primi all'host 0, i secondi block_size all'host 2 e così via)
        }
        Self::build_hosts(num_hosts, &owner, offsets, edges)
    }
    fn build_hosts(num_hosts: usize, owner: &[u32], offsets: &[usize], edges: &[u32]) -> Vec<Host>{
        let mut nodes_per_host: Vec<Vec<u32>> = vec![Vec::new(); num_hosts];
        for (node, &host) in owner.iter().enumerate(){
            nodes_per_host[host as usize].push(node as u32);
        }
        nodes_per_host.into_par_iter().enumerate().map(|(host_id, nodes)|{
            let sub_graph = Self::make_sub_graph(nodes, owner, offsets, edges);
            Host::new(host_id, num_hosts, sub_graph)
        }).collect()
        
    }
    fn make_sub_graph(nodes: Vec<u32>, owner: &[u32], offsets: &[usize], edges: &[u32]) -> SubGraph{
        let mut sub_offsets = Vec::with_capacity(nodes.len()+1);
        sub_offsets.push(0);
        let mut sub_edges = Vec::new();
        let mut edges_host= Vec::new();
        for &node in &nodes {
            for &neighbour in &edges[offsets[node as usize]..offsets[node as usize +1]] {
                sub_edges.push(neighbour);
                edges_host.push(owner[neighbour as usize]);
            }
            sub_offsets.push(sub_edges.len());
        }
        SubGraph { num_nodes: offsets.len()-1, nodes, offsets: sub_offsets, edges: sub_edges, edges_host }
    }
    // Effettua una visita BFS restituendo l'ordine di visita
    fn bfs_order(offsets: &[usize], edges: &[u32]) -> Vec<u32> {
        let nodes = offsets.len()-1;
        if nodes==0 {
            return Vec::new();
        }
        let mut visited = vec![false;nodes]; // lista dei nodi già visitati
        let mut order = Vec::with_capacity(nodes); // ordinamento trovato
        let mut queue = VecDeque::new(); // coda per la visita
        for node in 0..nodes {
            if visited[node] {
                continue;
                // se il nodo è già stato visitato significa che è già stato inserito in coda
            }
            visited[node] = true;
            queue.push_back(node as u32);
            while let Some(u) = queue.pop_front(){
                order.push(u);
                for &v in &edges[offsets[u as usize]..offsets[u as usize + 1]] {
                    if !visited[v as usize] {
                        visited[v as usize] = true; // Nodo entra in coda per la prima e ultima volta
                        queue.push_back(v);
                    }
                }
            }
        }
        order
    }
}
