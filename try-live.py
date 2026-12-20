"""The program against the live service, on Linux or macOS: two private tunnels, one after the other, with a made-up
service behind them and made-up content, and three of the free tools. About forty calls and seven megabytes.

  python3 -I try-live.py <program>

It prints one line for each step, and never an address or a key. It ends with 1 when a step failed.
"""
import hashlib, http.client, http.server, os, re, signal, stat, subprocess, sys, tempfile, threading, time
BIN, PATH, wrong = os.path.abspath(sys.argv[1]), '/hooks/pilot', []
sha = lambda b: hashlib.sha256(b).hexdigest()
seen, answer = [], {'status': 200, 'type': 'application/json', 'body': b'{"ok":true}'}

class Local(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def do_POST(self):
        seen.append({'path': self.path, 'headers': {k.lower(): v for k, v in self.headers.items()}, 'body': self.rfile.read(int(self.headers.get('Content-Length', 0)))})
        self.send_response(answer['status']); self.send_header('Content-Type', answer['type']); self.send_header('Content-Length', str(len(answer['body'])))
        self.send_header('Set-Cookie', 'a=1'); self.end_headers(); self.wfile.write(answer['body'])
    def log_message(self, *a): pass
server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Local); threading.Thread(target=server.serve_forever, daemon=True).start()

def step(name, work):
    t = time.monotonic()
    try: note = work(); print(f"  ok    {name}{': ' + note if note else ''} ({(time.monotonic() - t) * 1000:.0f} ms)", flush=True)
    except Exception as e: wrong.append(name); print(f'  FAIL  {name}: {type(e).__name__} {str(e)[:260]}', flush=True)
def same(a, b, what): assert a == b, f'{what}: {a!r} and not {b!r}'

class Tunnel:
    def __init__(self, before=(), ttl='5m'):
        self.file = os.path.join(tempfile.mkdtemp(prefix='aisense-pilot-'), 'visitor.key')
        self.p = subprocess.Popen([*before, BIN, 'tunnel', str(server.server_address[1]), '--path', PATH, '--ttl', ttl, '--max-requests', '100', '--visitor-key-file', self.file],
                                  stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.out, self.err = [], []
        for pipe, to in ((self.p.stdout, self.out), (self.p.stderr, self.err)): threading.Thread(target=lambda p=pipe, t=to: [t.append(l.decode()) for l in p], daemon=True).start()
        end = time.monotonic() + 45; self.host = None
        while not self.host:
            hit = re.search(r'^Public link  https://(aisense-[a-z0-9]{6}\.tunneltest\.net)/hooks/pilot$', ''.join(self.out), re.M)
            if hit: self.host = hit[1]
            elif self.p.poll() is not None or time.monotonic() > end: raise AssertionError(f"no link, exit {self.p.poll()}: {''.join(self.err).strip()}")
            else: time.sleep(0.02)
        self.key = open(self.file).read(); self.line = None
    def call(self, body=b'{}', method='POST', path=PATH, key=True, **headers):
        h = {'Content-Type': 'application/json', **{k.replace('_', '-'): v for k, v in headers.items()}}
        if key: h['Authorization'] = 'Bearer ' + (self.key if key is True else key)
        for attempt in (1, 2):
            try:
                if self.line is None: self.line = http.client.HTTPSConnection(self.host, timeout=30)
                self.line.request(method, path, body if method == 'POST' else None, h); r = self.line.getresponse(); return r.status, r.read(), r.headers
            except (http.client.RemoteDisconnected, ConnectionError, BrokenPipeError):
                self.line = None
                if attempt == 2: raise
    def ended(self, seconds=10):
        code = self.p.wait(seconds); time.sleep(0.3); return code

print('Two private tunnels through the live service', flush=True)
one = None
def begin():
    global one
    one = Tunnel(before=['nohup'])
    assert re.fullmatch(r'[A-Za-z0-9_-]{43}', one.key) and one.key not in ''.join(one.out + one.err), 'the key is shown'
    same(stat.S_IMODE(os.stat(one.file).st_mode), 0o600, 'the mode of the key file')
    return 'the key file is for its owner alone (0600)'
step('started with nohup: the program asks for a private tunnel, connects and shows the link', begin)
if one:
    def refused():
        got = [one.call(key=None)[0], one.call(key='A' * 43)[0], one.call(path='/hooks/other')[0], one.call(method='GET')[0], one.call(Content_Type='image/png')[0]]
        same(got, [401, 401, 404, 405, 415], 'no key, a wrong key, another path, GET, a picture'); same(len(seen), 0, 'calls at the local service'); return ' '.join(map(str, got))
    step('what a caller gets wrong is refused, and the local service hears none of it', refused)
    def exact():
        body = '{"quantity":  2, "text": "bl\u00e5b\u00e6r"}\r\n'.encode(); answer.update(status=201, body='{"received": true,  "text":"bl\u00e5b\u00e6r"}'.encode())
        status, raw, headers = one.call(body, Stripe_Signature='t=1,v1=abc', Cookie='private=1'); got = seen[-1]
        same((status, sha(raw), headers.get('Set-Cookie')), (201, sha(answer['body']), None), 'the answer')
        same((got['path'], sha(got['body']), got['headers'].get('stripe-signature'), got['headers'].get('authorization'), got['headers'].get('cookie')), (PATH, sha(body), 't=1,v1=abc', None, None), 'what came in')
        answer.update(status=200, body=b'{"ok":true}'); return 'both ways'
    step('a webhook arrives byte for byte, with its signature header and without the key', exact)
    def signed():
        form, page = b'payload=%7B%22type%22%3A%22block_actions%22%7D', b'<p>ok</p>'
        names = {'X-Slack-Signature': 'v0=abc', 'X-Slack-Request-Timestamp': '1800000000', 'X-Shopify-Hmac-Sha256': 'q83v', 'webhook-signature': 'v1,abc', 'X-Gitlab-Token': 'made-up'}
        answer.update(status=200, type='text/html; charset=utf-8', body=page)
        status, raw, headers = one.call(form, Content_Type='application/x-www-form-urlencoded', X_HTTP_Method_Override='DELETE', **{n.replace('-', '_'): v for n, v in names.items()}); got = seen[-1]
        same((status, raw, headers.get('Content-Type')), (200, page, 'text/plain; charset=utf-8'), 'the answer')
        same((got['body'], {n: got['headers'].get(n.lower()) for n in names}, got['headers'].get('x-http-method-override')), (form, names, None), 'what came in')
        answer.update(body=b''); status, raw, headers = one.call(); same((status, raw, headers.get('Content-Type')), (200, b'', None), 'an answer with nothing in it')
        answer.update(type='application/json', body=b'{"ok":true}'); return 'five headers in, and 200 as plain text back'
    step('a form arrives with what its sender signs with, and an answer in HTML keeps its status', signed)
    def twenty():
        times = []
        for _ in range(20): t = time.monotonic(); same(one.call()[0], 200, 'a call'); times.append((time.monotonic() - t) * 1000)
        times.sort(); return f'median {times[10]:.0f} ms, slowest {times[-1]:.0f} ms'
    step('twenty calls, one after another', twenty)
    def large():
        full = b'a' * 1_000_000; same((one.call(full, Content_Type='text/plain')[0], sha(seen[-1]['body'])), (200, sha(full)), 'the largest body')
        same(one.call(full + b'a', Content_Type='text/plain')[0], 413, 'one byte more')
        answer.update(type='text/plain', body=b'b' * 5_000_000); status, raw, _ = one.call(); same((status, sha(raw)), (200, sha(answer['body'])), 'the largest answer')
        answer.update(type='application/json', body=b'{"ok":true}'); return '1 000 000 in and 5 000 000 out'
    step('the largest body and the largest answer pass', large)
    def hangup():
        one.p.send_signal(signal.SIGHUP); time.sleep(1); same(one.p.poll(), None, 'the program after a hangup'); same(one.call()[0], 200, 'a call afterwards'); return 'it lives, and a call passes'
    step('the terminal is closed (SIGHUP) while it runs under nohup', hangup)
    def term():
        one.p.send_signal(signal.SIGTERM); same(one.ended(), 0, 'exit'); assert 'Stopped. The address is closed.\n' in ''.join(one.out), one.out[-1:]
        same((os.path.exists(one.file), one.call()[0]), (False, 410), 'the key file, and a call afterwards'); return 'exit 0, the key file is gone, then 410'
    step('a service manager stops it (SIGTERM)', term)
def ctrl_c():
    two = Tunnel(ttl='2m'); same(two.call()[0], 200, 'a call'); two.p.send_signal(signal.SIGINT); same(two.ended(), 0, 'exit')
    same((os.path.exists(two.file), two.call()[0]), (False, 410), 'the key file, and a call afterwards'); return 'exit 0, the key file is gone, then 410'
step('a second tunnel, and Ctrl+C (SIGINT)', ctrl_c)
def tools():
    place = tempfile.mkdtemp(prefix='aisense-tools-'); text = 'bl\u00e5b\u00e6r\n'.encode()
    def run(*words, stdin=None):
        p = subprocess.run([BIN, *words], input=stdin, capture_output=True, timeout=60, cwd=place, env={**os.environ, 'HOME': place, 'XDG_CACHE_HOME': place})
        same(p.returncode, 0, f'{words[0]} {p.stderr.decode()[:200]}'); return p.stdout.decode()
    listed = run('tools').splitlines(); assert any(l.startswith('hash_data ') for l in listed), 'no hash_data in the list'
    same(run('hash_data', 'algorithm=sha256', 'data=@-', '--get', 'sha256_hash', stdin=text), sha(text) + '\n', 'the hash')
    run('create_qr_code', 'text=https://example.com', '--save', 'qr.png')
    same(run('read_qr_code', 'image_base64=@qr.png', '--get', 'qrcode_content'), 'https://example.com\n', 'what the picture says')
    return 'a hash of standard input, and a QR code as a file and read back'
step('the free tools as commands', tools)
if one and one.p.poll() is None: one.p.kill()
print('pilot: passed' if not wrong else f'pilot: {len(wrong)} steps FAILED'); raise SystemExit(1 if wrong else 0)
