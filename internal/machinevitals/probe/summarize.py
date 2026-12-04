import sys, statistics as st
for path in sys.argv[1:]:
    rows = [l.rstrip("\n").split("\t") for l in open(path) if l.strip()]
    if not rows: continue
    if "=" in rows[-1][2] if len(rows[-1])>2 else False:
        def val(r, k):
            for c in r:
                if c.startswith(k+"="): return c.split("=",1)[1]
        cols = ["busy","availGB","psi_mem","psi_io","psi_cpu","level"]
        data = {k:[val(r,k) for r in rows] for k in cols}
    else:
        head = rows[0]; body = rows[1:]
        data = {k:[r[i] for r in body if len(r)>i] for i,k in enumerate(head)}
    out = [path.split("/")[-1], f"n={len(next(iter(data.values())))}"]
    for k in ["busy","availGB","psi_mem","psi_io","psi_cpu"]:
        xs = [float(x) for x in data.get(k,[]) if x not in (None,"-","")]
        if xs:
            xs.sort(); out.append(f"{k} min={xs[0]:.2f} p50={st.median(xs):.2f} p95={xs[int(len(xs)*.95)-1 if len(xs)>1 else 0]:.2f} max={xs[-1]:.2f}")
    lv = [x for x in data.get("level",[]) if x]
    if lv: out.append("levels=" + ",".join(sorted(set(lv))))
    print(" | ".join(out))
