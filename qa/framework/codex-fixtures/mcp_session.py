#!/usr/bin/env python3
# A Claude-shaped session that runs `session-bridge mcp` as its child, so the
# MCP server identifies this process as its caller (ancestor pid), as a real
# Claude does. stdin/stdout are passed to the MCP server unchanged.
#   mcp_session.py <bin> <name> <session_id>   (cwd = the project folder)
import json, os, socket, subprocess, sys

bin_, name, sid = sys.argv[1:4]
home = os.environ.get("CLAUDE_CONFIG_DIR") or os.path.join(os.environ["HOME"], ".claude")
inbox_dir = os.path.join(home, "i")
os.makedirs(inbox_dir, mode=0o700, exist_ok=True)
inbox = os.path.join(inbox_dir, name + ".sock")
if os.path.exists(inbox):
    os.unlink(inbox)
server = socket.socket(socket.AF_UNIX)
server.bind(inbox)
os.chmod(inbox, 0o600)
server.listen(8)
record = {"pid": os.getpid(), "sessionId": sid, "cwd": os.getcwd(), "messagingSocketPath": inbox,
          "name": name, "status": "idle", "kind": "interactive"}
path = os.path.join(home, "sessions", f"{os.getpid()}.json")
with open(path, "w") as f:
    json.dump(record, f)
try:
    sys.exit(subprocess.call([bin_, "mcp"]))
finally:
    os.unlink(path)
