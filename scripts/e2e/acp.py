#!/usr/bin/env python3
"""End-to-end ACP check through bramble's stdio bridge.
Runs `bramble pipe <dir> <agent>`, speaks ACP (newline-delimited JSON-RPC):
initialize -> session/new -> session/prompt, prints streamed agent text,
auto-allows nothing (permission requests get 'cancelled'). Exit 0 = PASS.
usage: acp.py acp:claude|acp:gemini DIR "prompt" [expect-substring]"""
import json, os, queue, subprocess, sys, threading, time

agent, cwd, prompt = sys.argv[1], os.path.abspath(sys.argv[2]), sys.argv[3]
want = sys.argv[4] if len(sys.argv) > 4 else None
p = subprocess.Popen(["bramble", "pipe", cwd, agent], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
q = queue.Queue()
def reader():
    for line in p.stdout:
        line = line.strip()
        if line:
            try: q.put(json.loads(line))
            except ValueError: pass
threading.Thread(target=reader, daemon=True).start()
nid = [0]
def call(method, **params):
    nid[0] += 1
    p.stdin.write((json.dumps({"jsonrpc": "2.0", "id": nid[0], "method": method, "params": params}) + "\n").encode()); p.stdin.flush()
    return nid[0]
text = []
def result(i, what, t=180):
    end = time.time() + t
    while time.time() < end:
        try: m = q.get(timeout=0.5)
        except queue.Empty: continue
        if m.get("method") == "session/update":
            u = m["params"]["update"]
            if u.get("sessionUpdate") == "agent_message_chunk" and u["content"].get("type") == "text":
                text.append(u["content"]["text"])
            continue
        if m.get("method") == "session/request_permission":
            p.stdin.write((json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": {"outcome": {"outcome": "cancelled"}}}) + "\n").encode()); p.stdin.flush()
            continue
        if m.get("id") == i:
            if "error" in m: sys.exit(f"FAIL {what}: {m['error']}")
            return m["result"]
    sys.exit(f"FAIL: no {what} reply in {t}s")

r = result(call("initialize", protocolVersion=1, clientCapabilities={"fs": {"readTextFile": False, "writeTextFile": False}, "terminal": False}), "initialize", 60)
print("initialize ok: protocol", r.get("protocolVersion"), "auth", [a.get("id") for a in r.get("authMethods", [])])
s = result(call("session/new", cwd=cwd, mcpServers=[]), "session/new", 90)
sid = s["sessionId"]; print("session:", sid[:12])
r = result(call("session/prompt", sessionId=sid, prompt=[{"type": "text", "text": prompt}]), "session/prompt", 240)
out = "".join(text).strip()
print("stop:", r.get("stopReason"), "| reply:", out[:200].replace("\n", " "))
if want and want.lower() not in out.lower(): sys.exit(f"FAIL: {want!r} not in reply")
print("PASS", agent)
p.stdin.close(); p.terminate()
