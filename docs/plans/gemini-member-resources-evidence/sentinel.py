import sys, time, json
open(sys.argv[1], "w").write("started")
for line in sys.stdin:
    try: m=json.loads(line)
    except: continue
    if m.get("method")=="initialize":
        print(json.dumps({"jsonrpc":"2.0","id":m["id"],"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"s","version":"1"}}}),flush=True)
    elif m.get("method")=="tools/list":
        print(json.dumps({"jsonrpc":"2.0","id":m["id"],"result":{"tools":[]}}),flush=True)
