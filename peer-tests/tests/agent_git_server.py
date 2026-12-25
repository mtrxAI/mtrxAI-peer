"""Git over HTTPS for tests: `me/public.git` can be read by everyone, everything else needs the login.

Usage: agent_git_server.py <repositories> <certificate> <key> <user:password>. Prints its port.
"""

import base64
import os
import ssl
import subprocess
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT, CERT, KEY, LOGIN = sys.argv[1:5]
AUTH = "Basic " + base64.b64encode(LOGIN.encode()).decode()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def body(self):
        if self.headers.get("Transfer-Encoding", "").lower() != "chunked":
            return self.rfile.read(int(self.headers.get("Content-Length") or 0))
        out = b""
        while size := int(self.rfile.readline().split(b";")[0], 16):
            out += self.rfile.read(size)
            self.rfile.readline()
        self.rfile.readline()
        return out

    def answer(self, status, headers, data):
        self.send_response(status)
        for k, v in headers:
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def handle_git(self):
        data = self.body()
        path, _, query = self.path.partition("?")
        if path.startswith("/me/moved.git/"):
            return self.answer(301, [("Location", self.path.replace("moved", "public"))], b"")
        login = self.headers.get("Authorization")
        public = path.startswith("/me/public.git/") and "receive-pack" not in self.path
        if login != AUTH and not public:
            return self.answer(401, [("WWW-Authenticate", 'Basic realm="git"')], b"")
        env = dict(
            os.environ,
            GIT_PROJECT_ROOT=ROOT,
            GIT_HTTP_EXPORT_ALL="1",
            PATH_INFO=path,
            QUERY_STRING=query,
            REQUEST_METHOD=self.command,
            CONTENT_TYPE=self.headers.get("Content-Type", ""),
            CONTENT_LENGTH=str(len(data)),
            HTTP_CONTENT_ENCODING=self.headers.get("Content-Encoding", ""),
            GIT_PROTOCOL=self.headers.get("Git-Protocol", ""),
            REMOTE_ADDR="127.0.0.1",
        )
        if login:
            env["REMOTE_USER"] = "me"
        out = subprocess.run(["git", "http-backend"], input=data, env=env, stdout=subprocess.PIPE).stdout
        head, _, data = out.replace(b"\r\n\r\n", b"\n\n", 1).partition(b"\n\n")
        headers = [tuple(x.strip() for x in h.split(":", 1)) for h in head.decode().splitlines()]
        status = next((int(v.split()[0]) for k, v in headers if k == "Status"), 200)
        self.answer(status, [(k, v) for k, v in headers if k != "Status"], data)

    do_GET = do_POST = handle_git

    def log_message(self, *_):
        pass


server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
tls.load_cert_chain(CERT, KEY)
server.socket = tls.wrap_socket(server.socket, server_side=True)
print(server.server_address[1], flush=True)
server.serve_forever()
