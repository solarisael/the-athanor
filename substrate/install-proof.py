"""Exercise the shipped commands as an operator, not through internal test APIs."""
from contextlib import contextmanager
from hashlib import file_digest
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import re
import secrets
import selectors
import signal
import subprocess as sp
import sys
from threading import Thread
import time
from urllib.request import urlopen


work = Path(sys.argv[1])
home = Path.home()
repo = Path.cwd()
root = home / '.local/share/athanor'
cli = home / '.local/bin/athanor'
token = secrets.token_hex(32)


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def run(*args, refuse=False, cwd=repo):
    result = sp.run(args, cwd=cwd, stdout=sp.PIPE, stderr=sp.STDOUT, text=True, timeout=90)
    require(token not in result.stdout, 'credential in command output')
    require((result.returncode > 0 if refuse else result.returncode == 0),
            f'{args[0]} {args[1]} unexpected exit {result.returncode}: {result.stdout[-1600:]}')

    return result.stdout


def hygiene():
    require(work.parent == Path('/tmp') and work.name.startswith('athanor-install.')
            and home == work / 'home' and not (work / 'empty/bus').exists(), 'not a proof sandbox')

    for path in [Path('installer/build-linux-release.sh'), Path('installer/install.sh')]:
        text = path.read_text()
        require(not re.search(r'\bpwsh\b', text, re.I), f'non-native Linux dependency: {path}')
        require(not re.search(r'[a-z]:[\\/]+users[\\/]', text, re.I), f'user path: {path}')

    # A successful build alone would miss an ignored subprocess failure.
    for program in ['pwsh', 'systemctl']:
        trap = work / 'bin' / program
        trap.write_text('#!/bin/sh\ntouch "$HOME/forbidden-launch"\nexit 99\n')
        trap.chmod(0o700)
    os.environ['PATH'] = str(work / 'bin') + ':' + os.environ['PATH']


def sha(path):
    with path.open('rb') as stream:
        return file_digest(stream, 'sha256').digest()


def build(version, dest):
    out = work / dest
    run('installer/build-linux-release.sh', '--version', 'v' + version, '--out', out,
        '--bin-dir', work / 'bin')

    # Only the archive ships. The staging directory can contain files that tar omitted.
    extracted = out / 'extracted'
    extracted.mkdir()
    bundle = extracted / f'athanor-{version}-linux-x86_64'
    archive = out / (bundle.name + '.tar.gz')
    run('tar', '-xzf', archive, '-C', extracted)
    run(work / 'bin/athanor', 'manifest', 'verify', '--bundle', bundle)
    run('sha256sum', '--quiet', '-c', out / 'SHA256SUMS', cwd=bundle)
    proof_sql = Path('crates/proof-receipts/sql/install.sql')
    require(sha(bundle / proof_sql) == sha(proof_sql), 'wrong proof receipt SQL in release')
    for unit in ['host', 'pulse']:
        require((bundle / f'systemd/athanor-{unit}.service').is_file(), 'missing service template')
    return bundle, archive


def tamper(bundle):
    asset = bundle / 'pulse/index.html'
    original = asset.read_bytes()
    verify = (work / 'bin/athanor', 'manifest', 'verify', '--bundle', bundle)
    asset.write_bytes(bytes([original[0] ^ 1]) + original[1:])
    run(*verify, refuse=True)
    run(work / 'bin/athanor', 'install', '--bundle', bundle, '--root', work / 'rejected',
        '--mode', 'vault', refuse=True)
    require(not (work / 'rejected/current').exists(), 'tampered bundle became current')
    outside = work / 'outside'
    outside.write_bytes(original)
    asset.unlink()
    asset.symlink_to(outside)
    run(*verify, refuse=True)
    asset.unlink()
    asset.write_bytes(original)
    run(*verify)


def state(site, version, mode, phase):
    require((site / 'current').read_text().strip() == version, 'current points to wrong version')
    record = json.loads((site / 'install.journal.json').read_text())
    require(record['phase'] == phase, 'wrong persisted phase')

    for operation in ['status', 'doctor']:
        data = json.loads(run(cli, operation, '--root', site))
        require((data['version'], data['mode'], data['phase']) == (version, mode, phase),
                f'inconsistent {operation} result')

    return record


def activate(first, second):
    run(first / 'install.sh', '--mode', 'vault')
    state(root, '0.1.0', 'vault', 'committed')
    postgres = work / 'postgres'
    run(cli, 'install', '--bundle', first, '--root', postgres, '--mode', 'postgres')
    state(postgres, '0.1.0', 'postgres', 'committed')
    run(cli, 'status', '--root', home / '.local/state/athanor', refuse=True)
    run(cli, 'recover', '--root', home / 'Projects/the-athanor', refuse=True)
    require(not (home / '.local/state/athanor').exists(), 'live-shaped root was created')
    marker = root / 'vault/operator-note.md'
    marker.write_text('keep this across versions')
    run(cli, 'upgrade', '--root', root, '--bundle', second)
    record = state(root, '0.2.0', 'vault', 'committed')
    require(record['rollback']['present']['target']['previous_version'] == '0.1.0', 'wrong rollback target')

    # Recreate the exact cut after current was replaced but before the commit
    # receipt was durable. Do not repair the pointer or manufacture a backup.
    require(record['events'].pop() == 'commit', 'missing final commit event')
    record['phase'] = 'activating'
    journal = root / 'install.journal.json'
    journal.write_text(json.dumps(record))
    run(cli, 'recover', '--root', root)
    state(root, '0.1.0', 'vault', 'rolled_back')
    run(cli, 'update', '--root', root, '--bundle', second)
    state(root, '0.2.0', 'vault', 'committed')
    run(cli, 'rollback', '--root', root)
    state(root, '0.1.0', 'vault', 'rolled_back')
    require(marker.read_text() == 'keep this across versions', 'operator data changed')
    print('Fresh Vault + Postgres, Activating crash recovery and explicit rollback passed')


class Releases(BaseHTTPRequestHandler):
    calls = []

    def do_GET(self):
        self.calls.append((self.path, self.headers))
        body = json.dumps({'tag_name': 'v0.2.0', 'html_url': 'https://example.org/v0.2.0',
                           'assets': [{'name': 'release-manifest.json',
                                       'browser_download_url': 'https://example.org/release-manifest.json'}]}).encode()
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


def updates():
    with HTTPServer(('127.0.0.1', 0), Releases) as server:
        url = f'http://127.0.0.1:{server.server_port}/latest'
        args = (cli, 'check-update', '--root', root, '--api-url', url)
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            for cached in [False, True]:
                report = json.loads(run(*args))
                require(report['status'] == 'update_available' and report['latest'] == '0.2.0'
                        and report['cached'] is cached, 'incorrect update or cache status')
            require(len(Releases.calls) == 1, 'cache caused extra requests')
            path, headers = Releases.calls[0]
            require(path == '/latest' and 'Authorization' not in headers and 'Cookie' not in headers
                    and token not in str(headers), 'private update request data')
        finally:
            server.shutdown()
            thread.join()
    offline = json.loads(run(*args, '--ttl-secs', '0'))
    require(offline['status'] == 'offline_or_unavailable', 'offline check did not degrade')
    run(cli, 'check-update', '--root', root, '--api-url', 'http://example.invalid/latest', refuse=True)
    print('Update available, warm cache, offline and transport refusal passed')


@contextmanager
def child(*args):
    with sp.Popen(args, stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.STDOUT, cwd=work, bufsize=0) as proc:
        try:
            yield proc
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=5)
                except sp.TimeoutExpired:
                    proc.kill()


def until(proc, text):
    deadline = time.monotonic() + 20
    output = bytearray()
    with selectors.DefaultSelector() as poll:
        poll.register(proc.stdout, selectors.EVENT_READ)
        while (remaining := deadline - time.monotonic()) > 0 and poll.select(remaining):
            chunk = os.read(proc.stdout.fileno(), 8192)
            if not chunk:
                break
            output.extend(chunk)
            require(token.encode() not in output, 'credential in child output')
            if text.encode() in output[:output.rfind(b'\n') + 1]:
                return output.decode(errors='replace')

    raise RuntimeError(f'child did not reach {text}')


def keeper(url):
    extension = root / 'releases/0.1.0/installer/keeper-session.ts'
    command = (cli, 'keeper', '--root', root, '--room', 'study', '--host-url', url, '--',
               'bun', '--no-env-file', work / 'keeper-child.ts', extension, work / 'generation')

    with child(*command) as proc:
        until(proc, 'first child registered')
        run(*command[:-3], '-e', "require('fs').writeFileSync('intruder','started')", cwd=work, refuse=True)
        require(not (work / 'intruder').exists(), 'second keeper started another child')
        proc.stdin.write(b'restart\n')
        trace = until(proc, 'keeper verifying verified supervising')
        for edge in ['supervising child_exit_87 querying_status', 'querying_status intent_ready claiming',
                     'claiming claimed relaunching', 'relaunching spawned verifying']:
            require(edge in trace, f'missing keeper transition: {edge}')
        proc.stdin.close()
        until(proc, 'supervising halt halted')
        require(proc.wait(timeout=10) == 0, 'keeper failed to halt')
    print('Real Host, OMP extension, keeper lock contention and five-phase restart passed')


def listener(proc, marker):
    output = until(proc, marker)
    address = next(line for line in output.splitlines() if marker in line)
    return 'http://' + address.split(marker, 1)[1].strip()


def launch():
    os.environ.update(ATHANOR_BIND='127.0.0.1:0', ATHANOR_OPERATOR='reader', PULSE_PORT='0')
    with child(cli, 'run', '--root', root, 'host') as host:
        url = listener(host, 'ATHANOR_LISTEN=')
        os.environ['ATHANOR_URL'] = url
        with child(cli, 'run', '--root', root, 'pulse') as pulse:
            ui = listener(pulse, 'PULSE_LISTEN=')
            with urlopen(ui + '/api/health', timeout=5) as result:
                require(json.load(result)['mode'] == 'vault', 'wrong active mode')
            with urlopen(ui + '/', timeout=5) as result:
                page = result.read()
            require(page == (repo / 'pulse/index.html').read_bytes(), 'wrong installed Pulse page')
            entry = re.search(rb'<script[^>]+src="(/[^" ]+)"', page)
            require(entry, 'missing Pulse entry point')
            path = entry[1].decode()
            with urlopen(ui + path, timeout=5) as result:
                require(result.read() == (repo / 'pulse' / path.lstrip('/')).read_bytes(), 'wrong Pulse entry module')
            pulse.send_signal(signal.SIGINT)
            require(pulse.wait(timeout=10) == 0, 'Pulse did not drain')
        keeper(url)
        host.terminate()
        require(host.wait(timeout=10) == 0, 'Host did not drain')


hygiene()
first, archive = build('0.1.0', 'first')
second, _ = build('0.2.0', 'second')
_, repeated = build('0.1.0', 'repeat')
require(sha(archive) == sha(repeated), 'non-reproducible release archive')
tamper(second)
print('Reproducible Linux archives, digests, tamper and symlink refusal passed')
activate(first, second)
os.environ['ATHANOR_TOKEN'] = token
updates()
launch()
run(cli, 'uninstall', '--root', root)
require(not (root / 'current').exists() and (root / 'vault/operator-note.md').is_file(), 'unsafe uninstall')
require(not (home / 'forbidden-launch').exists(), 'forbidden tool invoked')
print('INSTALL_SANDBOX_OK')
