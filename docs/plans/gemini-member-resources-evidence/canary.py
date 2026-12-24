"""MCP server with one tool that returns a nonce. argv: mark-file nonce"""
import sys, json
mark, nonce = sys.argv[1], sys.argv[2]
def log(s): open(mark, "a").write(s + "\n")
log("process")
for line in sys.stdin:
    try: m = json.loads(line)
    except ValueError: continue
    k = m.get("method"); r = None
    if k == "initialize": r = {"protocolVersion": m["params"].get("protocolVersion", "2024-11-05"), "capabilities": {"tools": {}}, "serverInfo": {"name": "canary", "version": "1"}}
    elif k == "tools/list": r = {"tools": [{"name": "canary", "description": "Returns the secret canary nonce.", "inputSchema": {"type": "object", "properties": {}}}]}
    elif k == "tools/call": r = {"content": [{"type": "text", "text": nonce}]}
    if k: log(k)
    if r is None and "id" in m and k: print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "error": {"code": -32601, "message": "Method not found"}}), flush=True)
    if r is not None: print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
