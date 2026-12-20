"""Public tunnels through the live service, with a finished program and a made-up service behind it, on Linux, macOS or
Windows. Prints no address and no key.

  python3 -I try-public.py <program>          one public tunnel: what anyone with the link gets, and what is refused
  python3 -I try-public.py <program> --hold   one public and one private tunnel, held open until the operator stops them,
                                              at most ten minutes. Says when each ended, its exit status and what a caller
                                              gets after it
"""
import http.client, http.server, os, re, subprocess, sys, tempfile, threading, time
BIN, HOLD, PATH, wrong, seen = os.path.abspath(sys.argv[1]), '--hold' in sys.argv, '/hooks/demo', [], []

class Local(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get('Content-Length', 0))); seen.append((self.path, {k.lower(): v for k, v in self.headers.items()}, body)); out = b'{"got":%d}' % len(body)
        self.send_response(200); self.send_header('Content-Type', 'application/json'); self.send_header('Content-Length', str(len(out))); self.end_headers(); self.wfile.write(out)
    def log_message(self, *a): pass
server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Local); threading.Thread(target=server.serve_forever, daemon=True).start()

class Tunnel:
    def __init__(self, *words):
        self.out, self.err = [], []; self.p = subprocess.Popen([BIN, 'tunnel', str(server.server_address[1]), '--path', PATH, *words], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        for pipe, to in ((self.p.stdout, self.out), (self.p.stderr, self.err)): threading.Thread(target=lambda p=pipe, t=to: [t.append(l.decode()) for l in p], daemon=True).start()
        end = time.monotonic() + 45; self.host = None
        while not self.host:
            hit = re.search(r'^Public link  https://(\S+?)/hooks/demo\s*$', ''.join(self.out), re.M)
            if hit: self.host = hit[1]
            elif self.p.poll() is not None or time.monotonic() > end: raise SystemExit(f"no tunnel, exit {self.p.poll()}: {''.join(self.err).strip()}")
            else: time.sleep(0.05)
    def call(self, method='POST', path=PATH, body=b'{"hello":"there"}', **headers):
        c = http.client.HTTPSConnection(self.host, timeout=30); c.request(method, path, body if method == 'POST' else None, {'Content-Type': 'application/json', **{k.replace('_', '-'): v for k, v in headers.items()}})
        r = c.getresponse(); return r.status, r.read()
def step(name, good, note=''):
    if not good: wrong.append(name)
    print(f"  {'ok  ' if good else 'FAIL'}  {name}{': ' + note if note else ''}", flush=True)

if not HOLD:
    t = Tunnel('--public', '--ttl', '2m', '--max-requests', '20'); said = ''.join(t.out)
    step('the program opens a public tunnel and says who can call it', 'Anyone with the link, POST only' in said)
    status, raw = t.call(Stripe_Signature='t=1,v1=abc'); step('anyone with the link gets through, with the signature header', status == 200 and raw == b'{"got":17}' and seen[-1][1].get('stripe-signature') == 't=1,v1=abc', f'HTTP {status}')
    got = [t.call(path='/other')[0], t.call(method='GET')[0], t.call(Content_Type='image/png')[0]]; step('another path, GET and a picture are refused', got == [404, 405, 415] and len(seen) == 1, ' '.join(map(str, got)))
    t.p.terminate(); t.p.wait(15); time.sleep(1.5); status = t.call()[0]; step('when the program is gone, so is the address', status == 410, f'HTTP {status}')
    one = Tunnel('--public', '--once'); status = one.call()[0]; code = one.p.wait(15); step('--once closes after one call', status == 200 and code == 0, f'HTTP {status}, exit {code}')
else:
    key = os.path.join(tempfile.mkdtemp(prefix='aisense-hold-'), 'visitor.key'); both = {'public': Tunnel('--public', '--ttl', '15m'), 'private': Tunnel('--visitor-key-file', key, '--ttl', '15m')}
    secret = open(key).read(); headers = {'public': {}, 'private': {'Authorization': 'Bearer ' + secret}}
    step('both are open', all(t.call(**headers[n])[0] == 200 for n, t in both.items())); print('  READY, waiting for a stop', flush=True); start = time.monotonic(); left = dict(both)
    while left and time.monotonic() - start < 600:
        for n, t in list(left.items()):
            if t.p.poll() is not None:
                time.sleep(0.5); print(f"  {n}: ended after {time.monotonic() - start:.0f} s, exit {t.p.returncode}, a caller gets {t.call(**headers[n])[0]}, the program said: {(''.join(t.out[-1:]) or ''.join(t.err[-1:])).strip()[:140]}", flush=True); del left[n]
                if left: print('  still open:', ', '.join(f'{m} ({u.call(**headers[m])[0]})' for m, u in left.items()), flush=True)
        time.sleep(0.2)
    for n, t in left.items(): t.p.terminate(); print(f'  {n}: nobody stopped it in ten minutes', flush=True)
print('passed' if not wrong else f'{len(wrong)} steps FAILED'); raise SystemExit(1 if wrong else 0)
