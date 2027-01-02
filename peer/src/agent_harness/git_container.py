"""The container's side of Git's network access; see `git_access.rs`.

The peer starts this next to a command of the agent and talks to it over stdin and stdout. Git reaches
it on loopback, over HTTP and through a stand-in for `ssh`. Every conversation is passed to the peer,
which decides about it and signs in: no key or password enters the container.

A frame is the stream's number, a tag and the length of the data that follows. The tags are the ones
of `agent_sandbox::tunnel`. Everything ends when the peer closes stdin.
"""
import base64
import hmac
import http.server
import itertools
import json
import os
import queue
import secrets
import shutil
import socketserver
import struct
import sys
import tempfile
import threading
import urllib.parse

MAX_DATA = 256 * 1024
# Other users of the computer could share the loopback device.
TOKEN = secrets.token_hex(16)

SSH = '''import json, os, socket, struct, sys, threading
args, port = sys.argv[1:], None
while args and args[0].startswith("-"):
    a = args.pop(0)
    if a == "-p" and args:
        port = int(args.pop(0))
    elif a == "-o" and args:
        args.pop(0)
    elif a not in ("-4", "-6"):
        sys.exit("mtrxAI: unsupported ssh option")
if not args:
    sys.exit("mtrxAI: no host")
request = {"kind": "ssh", "destination": args[0], "port": port, "command": " ".join(args[1:]), "protocol": os.environ.get("GIT_PROTOCOL")}
try:
    s = socket.create_connection(("127.0.0.1", PORT))
except OSError:
    sys.exit("mtrxAI: git access ended together with the command that started it")
s.sendall(json.dumps([TOKEN, request]).encode() + b"\\n")
def up():
    try:
        while True:
            d = os.read(0, 65536)
            if not d:
                break
            s.sendall(d)
        s.shutdown(socket.SHUT_WR)
    except OSError:
        pass
threading.Thread(target=up, daemon=True).start()
r, code = s.makefile("rb"), 1
while True:
    head = r.read(5)
    if len(head) < 5:
        break
    tag, size = struct.unpack(">cI", head)
    data = r.read(size)
    if tag == b"X":
        code = int(data)
        break
    to = sys.stdout.buffer if tag == b"D" else sys.stderr.buffer
    to.write(data)
    to.flush()
os._exit(code)
'''

peer_in, peer_out = sys.stdin.buffer, sys.stdout.buffer
writing = threading.Lock()
numbers = itertools.count(1)
streams = {}


class Stream:
    def __init__(self, request):
        self.number = next(numbers)
        self.frames = queue.Queue(32)
        streams[self.number] = self
        self.send(b"O", json.dumps(request).encode())

    def send(self, tag, data=b""):
        with writing:
            peer_out.write(struct.pack(">IcI", self.number, tag, len(data)) + data)
            peer_out.flush()

    def close(self):
        streams.pop(self.number, None)


class Http(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def body(self):
        if self.headers.get("Transfer-Encoding", "").lower() == "chunked":
            while True:
                left = int(self.rfile.readline().split(b";")[0], 16)
                if not left:
                    self.rfile.readline()
                    return
                yield from self.part(left)
                self.rfile.readline()
        else:
            yield from self.part(int(self.headers.get("Content-Length") or 0))

    def part(self, left):
        while left:
            data = self.rfile.read(min(left, MAX_DATA))
            if not data:
                raise EOFError
            left -= len(data)
            yield data

    def text(self, status, text):
        self.send_response(status)
        self.send_header("Content-Type", "text/plain; charset=utf-8")
        self.send_header("Content-Length", str(len(text)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(text)

    def serve(self):
        self.close_connection = True
        parts = self.path.split("/", 3)
        if len(parts) < 4 or not hmac.compare_digest(parts[1].encode(), TOKEN.encode()):
            return self.text(404, b"not found\n")
        login, _, host = parts[2].rpartition("@")
        headers = [[k.lower(), v] for k, v in self.headers.items()]
        user = urllib.parse.unquote(login) or None
        if ":" in login:
            # A password written in the address is the command's own.
            headers.append(["authorization", "Basic " + base64.b64encode(urllib.parse.unquote_to_bytes(login)).decode()])
            user = None
        stream = Stream({"kind": "http", "method": self.command, "host": host, "path": "/" + parts[3], "user": user, "headers": headers})
        try:
            for data in self.body():
                stream.send(b"D", data)
            stream.send(b"Z")
            self.answer(stream)
        finally:
            stream.close()

    def answer(self, stream):
        said, started = b"", False
        while True:
            tag, data = stream.frames.get()
            if tag == b"E":
                said += data
            elif tag == b"H":
                head = json.loads(data)
                if head["status"] >= 400 and said:
                    # Git shows it to the agent.
                    return self.text(head["status"], said)
                self.send_response(head["status"])
                for k, v in head["headers"]:
                    if k == "location":
                        v = v.replace("https://", "/" + TOKEN + "/", 1)
                    self.send_header(k, v)
                self.send_header("Transfer-Encoding", "chunked")
                self.send_header("Connection", "close")
                self.end_headers()
                started = True
            elif tag == b"D" and started and data:
                self.wfile.write(b"%x\r\n" % len(data) + data + b"\r\n")
            elif tag == b"X":
                if not started:
                    return self.text(502, said or b"no answer\n")
                # Without the last chunk Git knows that the answer is incomplete.
                if data == b"0":
                    self.wfile.write(b"0\r\n\r\n")
                return

    do_GET = do_POST = serve


class Ssh(socketserver.StreamRequestHandler):
    def handle(self):
        token, request = json.loads(self.rfile.readline(65536))
        if not hmac.compare_digest(str(token).encode(), TOKEN.encode()):
            return
        stream = Stream(request)

        def up():
            try:
                while True:
                    data = self.rfile.read1(65536)
                    if not data:
                        break
                    stream.send(b"D", data)
            except OSError:
                pass
            stream.send(b"Z")

        pump = threading.Thread(target=up, daemon=True)
        pump.start()
        try:
            while True:
                tag, data = stream.frames.get()
                self.wfile.write(struct.pack(">cI", tag, len(data)) + data)
                if tag == b"X":
                    break
        finally:
            stream.close()
        # The other end closes first, or what it has not read yet would be lost.
        pump.join()


class Server(socketserver.ThreadingTCPServer):
    daemon_threads = True
    request_queue_size = 64

    def handle_error(self, *_):
        pass


def listen(handler):
    server = Server(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server.server_address[1]


def main():
    folder = tempfile.mkdtemp(prefix="mtrxai-git-")
    try:
        base = "http://127.0.0.1:%d/%s/" % (listen(Http), TOKEN)
        config, ssh = os.path.join(folder, "gitconfig"), os.path.join(folder, "ssh.py")
        with open(config, "w") as f:
            f.write('[include]\n\tpath = /etc/gitconfig\n[url "%s"]\n\tinsteadOf = https://\n[http "%s"]\n\tproxy = ""\n' % (base, base))
        with open(ssh, "w") as f:
            f.write("PORT, TOKEN = %d, %r\n%s" % (listen(Ssh), TOKEN, SSH))
        peer_out.write(json.dumps({"config": config, "ssh": ssh}).encode() + b"\n")
        peer_out.flush()
        while True:
            head = peer_in.read(9)
            if len(head) < 9:
                return
            number, tag, size = struct.unpack(">IcI", head)
            frame = (tag, peer_in.read(size))
            while number in streams:
                try:
                    streams[number].frames.put(frame, timeout=1)
                    break
                except (queue.Full, KeyError):
                    pass
    finally:
        shutil.rmtree(folder, ignore_errors=True)
        os._exit(0)


main()
