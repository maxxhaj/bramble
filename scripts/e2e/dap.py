#!/usr/bin/env python3
"""End-to-end debugger check through brambled's stdio bridge.

    dap.py ADAPTER PROGRAM LINE [VAR]
    e.g. dap.py dap:gdb ./a.out 7 x   |   dap.py dap:python t.py 3 x

Runs `bramble pipe <dir> <adapter>`, speaks DAP: initialize, launch,
breakpoint at LINE, run to it, read the stack and locals (expects VAR),
continue to exit. Exit status 0 only if every step happened.
"""
import json, os, queue, subprocess, sys, threading, time

adapter, prog, line = sys.argv[1], os.path.abspath(sys.argv[2]), int(sys.argv[3])
want = sys.argv[4] if len(sys.argv) > 4 else None
p = subprocess.Popen(["bramble", "pipe", os.path.dirname(prog), adapter],
                     stdin=subprocess.PIPE, stdout=subprocess.PIPE)
q, seq = queue.Queue(), [0]

def reader():
    f = p.stdout
    while True:
        hdr = b""
        while not hdr.endswith(b"\r\n\r\n"):
            c = f.read(1)
            if not c:
                return
            hdr += c
        n = int([l for l in hdr.decode().split("\r\n") if l.lower().startswith("content-length")][0].split(":")[1])
        q.put(json.loads(f.read(n)))
threading.Thread(target=reader, daemon=True).start()

def send(cmd, **args):
    seq[0] += 1
    b = json.dumps({"seq": seq[0], "type": "request", "command": cmd, "arguments": args}).encode()
    p.stdin.write(b"Content-Length: %d\r\n\r\n" % len(b) + b); p.stdin.flush()
    return seq[0]

seen = []
def wait(pred, what, t=30):
    end = time.time() + t
    for m in seen:
        if pred(m): seen.remove(m); return m
    while time.time() < end:
        try: m = q.get(timeout=0.5)
        except queue.Empty: continue
        if pred(m): return m
        seen.append(m)
    sys.exit(f"FAIL: no {what} (got {[x.get('event') or x.get('command') for x in seen]})")

def resp(s, what):
    m = wait(lambda m: m.get("type") == "response" and m.get("request_seq") == s, what)
    if not m.get("success"): sys.exit(f"FAIL {what}: {m.get('message')}")
    return m

r = resp(send("initialize", clientID="bramble", adapterID=adapter, linesStartAt1=True, columnsStartAt1=True, pathFormat="path"), "initialize")
print("initialize ok:", ", ".join(k for k, v in (r.get("body") or {}).items() if v is True)[:120])
src = prog + ".c" if os.path.exists(prog + ".c") else prog
launch = dict(program=prog, cwd=os.path.dirname(prog))
if adapter == "dap:python": launch.update(console="internalConsole", justMyCode=True)
# DAP lets `initialized` arrive before or after launch (gdb: right after
# initialize, and it runs the program on launch; debugpy/lldb: after launch).
# Configure on `initialized` whenever it comes, like VS Code does.
def configure():
    r = resp(send("setBreakpoints", source={"path": src}, breakpoints=[{"line": line}]), "setBreakpoints")
    print("breakpoint:", r["body"]["breakpoints"][0].get("verified"))
    resp(send("configurationDone"), "configurationDone")
early = None
try: early = wait(lambda m: m.get("event") == "initialized", "initialized", t=1)
except SystemExit: pass
if early: configure()
ls = send("launch", **launch)
if not early:
    wait(lambda m: m.get("event") == "initialized", "initialized event")
    configure()
resp(ls, "launch")
st = wait(lambda m: m.get("event") == "stopped", "stopped event")
tid = st["body"].get("threadId") or 1
print("stopped:", st["body"]["reason"])
fr = resp(send("stackTrace", threadId=tid), "stackTrace")["body"]["stackFrames"][0]
print(f"frame: {fr['name']} line {fr['line']}")
sc = resp(send("scopes", frameId=fr["id"]), "scopes")["body"]["scopes"][0]
vs = resp(send("variables", variablesReference=sc["variablesReference"]), "variables")["body"]["variables"]
print("locals:", ", ".join(f"{v['name']}={v['value']}" for v in vs[:6]))
if want and not any(v["name"] == want for v in vs): sys.exit(f"FAIL: {want} not in locals")
resp(send("continue", threadId=tid), "continue")
wait(lambda m: m.get("event") in ("exited", "terminated"), "exit")
print("PASS", adapter)
p.stdin.close(); p.wait(5)
