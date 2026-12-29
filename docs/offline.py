"""Exercise the published Skylight templates with disposable, synthetic data only."""
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from string import Template
from urllib.parse import parse_qs

GUIDE = Path(__file__).with_name("dekopon-skylight.md").read_text()
CHECK = ["dekopon-brokerd", "check", "--materialized", "broker.yaml"]
EVENTS = "/api/frames/frame-test/calendar_events"
QUERY = "?date_min=2027-01-05&date_max=2027-01-06&timezone=UTC"


def assemble(root, authority, revision):
    for name in ("broker.yaml", "secret-map.yaml", "policies.cedar"):
        pattern = r"^```(?:yaml|cedar)\n(?:#|//) " + re.escape(name) + r"\n(.*?)^```"
        reader, addition = re.findall(pattern, GUIDE, re.M | re.S)
        text = reader if revision == "reader" else reader + addition
        (root / name).write_text(Template(text).substitute(
            root=root, authority=authority, uid=os.getuid(), revision=revision))


class Fixture(BaseHTTPRequestHandler):
    timeout = 10

    def serve(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        self.server.calls.append((self.command, self.path))
        if self.path == "/oauth/token":
            if parse_qs(body.decode()).get("refresh_token") != [self.server.seed]:
                self.send_error(400)
                return
            response = {"access_token": self.server.access, "refresh_token": "demo-rotation",
                        "expires_in": 86400}
        elif self.headers.get("Authorization") != "Bearer " + self.server.access:
            self.send_error(401)
            return
        elif self.path == "/api/user":
            response = {"data": {"id": "demo-account"}}
        elif self.command == "POST":
            self.send_response(204)
            self.end_headers()
            return
        else:
            response = {"data": []}
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps(response).encode())

    do_GET = do_POST = do_PUT = do_DELETE = serve


@contextmanager
def serve_broker(root, expect_rotation):
    record = root / "skylight.json"
    previous = record.stat().st_ino if record.exists() else None
    with subprocess.Popen(["dekopon-brokerd", "--config", "broker.yaml"], cwd=root,
                          stdout=subprocess.DEVNULL) as broker:
        try:
            # Wait for scheduled adoption before making any request that could refresh on use.
            for _ in range(600):
                if broker.poll() is not None:
                    raise RuntimeError(f"broker exited with status {broker.returncode}")
                if (root / "broker.sock").exists() and record.exists():
                    if not expect_rotation or record.stat().st_ino != previous:
                        yield
                        return
                time.sleep(0.1)
            raise TimeoutError("waiting for broker socket and scheduled rotation")
        finally:
            broker.terminate()
            try:
                broker.wait(timeout=15)
            except subprocess.TimeoutExpired:
                broker.kill()
                raise


def invoke(root, action, fields):
    # Broker v1alpha2 uses length-prefixed JSON and a Unix descriptor for component stdout.
    span = os.urandom(8).hex()
    ident = "demo-" + span
    request = {
        "operation": "invoke", "streams": {"stdin": False},
        "attestation": {"subjects": ["drn:fauxlack:user:demo:ucaller"],
                        "agent": "calendar-demo", "invocation": ident},
        "invocation": {"id": ident, "capability": "skylight-private." + action,
                       "traceParent": f"00-{os.urandom(16).hex()}-{span}-01",
                       "input": fields},
    }
    data = json.dumps({"apiVersion": "dekopon.dev/broker/v1alpha2", "request": request}).encode()
    out, writer = socket.socketpair()
    with out, writer, socket.socket(socket.AF_UNIX) as peer:
        peer.settimeout(30)
        peer.connect(str(root / "broker.sock"))
        socket.send_fds(peer, [len(data).to_bytes(4, "big") + data], [writer.fileno()])
        with peer.makefile("rb") as stream:
            size = int.from_bytes(stream.read(4), "big")
            response = json.loads(stream.read(size))["response"]
            if response["type"] != "invocation":
                raise RuntimeError(response)
            return response["result"]


def exercise(root, server, component):
    shutil.copyfile(component, root / "skylight.wasm")
    server.calls = []

    def probe(action, fields, expected=None):
        result = invoke(root, action, fields)
        if expected:
            valid = result["outcome"] == "Succeeded" and server.calls == [expected]
        else:
            valid = (result["outcome"] == "Denied" and result["error"] == "unconstrained-capability"
                     and not server.calls)
        if not valid:
            raise RuntimeError(f"{action}: {result}, HTTP: {server.calls}")
        print(action, result["outcome"], " ".join(expected) if expected else result["error"], flush=True)
        server.calls.clear()

    for step in ("reader", "create", "reconnect"):
        print(step, flush=True)
        create = step == "create"
        rotate = step in ("reader", "reconnect")
        assemble(root, f"127.0.0.1:{server.server_port}", "create" if create else "reader")
        if rotate:
            server.seed = "demo-seed-" + step
            server.access = "demo-access-value-" + step
            (root / "skylight.seed").write_text(server.seed)
        subprocess.run(CHECK, cwd=root, check=True, timeout=60)
        with serve_broker(root, expect_rotation=rotate):
            if server.calls != ([("POST", "/oauth/token")] if rotate else []):
                raise RuntimeError(f"unexpected seed exchanges: {server.calls}")
            server.calls.clear()
            probe("account.read", {}, ("GET", "/api/user"))
            frame = {"frameId": "frame-test"}
            event = dict(frame, eventId="event-test")
            dates = dict(frame, dateMin="2027-01-05", dateMax="2027-01-06", timezone="UTC")
            new = dict(frame, summary="Example", startsAt="2027-01-05T15:00:00Z")
            probe("calendar.events.list", dates, ("GET", EVENTS + QUERY))
            probe("calendar.events.create", new, ("POST", EVENTS) if create else None)
            probe("calendar.events.update", dict(event, summary="Updated"))
            probe("calendar.events.delete", event)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("Usage: python3 docs/offline.py path/to/skylight.wasm")
    os.umask(0o077)
    with tempfile.TemporaryDirectory() as directory, HTTPServer(("127.0.0.1", 0), Fixture) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            exercise(Path(directory).resolve(), server, sys.argv[1])
        finally:
            server.shutdown()
