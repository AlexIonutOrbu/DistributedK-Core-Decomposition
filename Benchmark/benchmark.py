import time
from pathlib import Path

import networkx as nx

BASE = Path(__file__).resolve().parent
GRAFI_DIR = BASE / "../grafi"
OUT_DIR = BASE / "risultati_python"
SKIP_PREFIXES = ("expected",)  # file nella cartella che non sono grafi


def elabora(path: Path) -> dict:
    # Caricamento del grafo (ignorando i commenti #)
    G = nx.read_edgelist(path, nodetype=int, comments="#", create_using=nx.Graph(), data = False)
    # Rimuove i self-loop e i nodi isolati, esattamente come
    G.remove_edges_from(nx.selfloop_edges(G))
    G.remove_nodes_from(list(nx.isolates(G)))

    t_inizio = time.perf_counter()
    core_numbers = nx.core_number(G)  # Batagelj-Zaveršnik
    t_fine = time.perf_counter()

    out_path = OUT_DIR / f"{path.stem}.txt"
    with open(out_path, "w") as f:
        for node_id, k in sorted(core_numbers.items()):
            f.write(f"{node_id} {k}\n")

    return {
        "grafo": path.name,
        "nodi": G.number_of_nodes(),
        "archi": G.number_of_edges(),
        "tempo_ms": (t_fine - t_inizio) * 1000,
        "k_max": max(core_numbers.values()),
        "k_avg": sum(core_numbers.values()) / G.number_of_nodes(),
    }


def main():
    OUT_DIR.mkdir(exist_ok=True)
    grafi = sorted(
        p for p in GRAFI_DIR.glob("*.txt") if not p.name.startswith(SKIP_PREFIXES)
    )
    if not grafi:
        print(f"Nessun grafo trovato in {GRAFI_DIR}")
        return

    risultati = []
    for i, path in enumerate(grafi, 1):
        print(f"[{i}/{len(grafi)}] {path.name} ...", end=" ", flush=True)
        try:
            r = elabora(path)
        except Exception as e:  # Nel caso un grafo sia malformato salta l'iterazione
            print(f"ERRORE: {e}")
            continue
        risultati.append(r)
        print(f"{r['nodi']} nodi, {r['archi']} archi, {r['tempo_ms']:.3f} ms, k_max={r['k_max']}")

    # Riepilogo
    riep_path = OUT_DIR / "riepilogo.csv"
    with open(riep_path, "w") as f:
        f.write("grafo,nodi,archi,tempo_ms,k_max,k_avg\n")
        for r in risultati:
            f.write(
                f"{r['grafo']},{r['nodi']},{r['archi']},"
                f"{r['tempo_ms']:.3f},{r['k_max']},{r['k_avg']:.2f}\n"
            )
    print(f"\nRisultati in {OUT_DIR}/ (riepilogo: {riep_path.name})")


if __name__ == "__main__":
    main()