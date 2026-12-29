# Fixed /usr/bin/python3 -IBc program. The only input is one JSON request.
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys


def require(ok):
    if not ok:
        sys.exit(1)


def flatpak(*args, quiet=False):
    return subprocess.run(
        ['/usr/bin/flatpak', *args], check=True, stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL if quiet else subprocess.PIPE,
        stderr=subprocess.DEVNULL, text=True,
    ).stdout


p = json.load(sys.stdin)
require(sys.platform == 'linux' and os.geteuid() != 0)
os.environ.update(PATH='/usr/bin:/bin', LC_ALL='C', FLATPAK_FANCY_OUTPUT='0')
identity = hashlib.sha256(Path('/etc/machine-id').read_bytes() + str(os.geteuid()).encode()).hexdigest()
# A remote named flathub is not enough: reject re-pointed and unsigned repos.
sources = flatpak('remotes', '--user', '--columns=name,url,options').splitlines()
require(any(row[0] == 'flathub' and row[1].rstrip('/') in (
    'https://dl.flathub.org/repo', 'https://flathub.org/repo')
    and not any(flag in line for flag in ('no-gpg-verify', 'disabled'))
    for line in sources if len(row := line.split('\t')) >= 2))
if p['action'] == 'probe':
    print(json.dumps(identity))
    sys.exit(0)
require(p['identity'] == identity and p['action'] in ('download', 'install'))
app = p['package']
arch = flatpak('--default-arch').strip()
ref = 'app/' + app + '/' + arch + '/stable'
install = p['action'] == 'install'
args = ['install', '--user', '--noninteractive', '-y', 'flathub', ref]
if not install:
    args.insert(2, '--no-deploy')
flatpak(*args, quiet=True)
if install:
    rows = flatpak('list', '--user', '--app', '--columns=application,branch,origin,version').splitlines()
    versions = [row[3] for line in rows if len(row := line.split('\t')) == 4
                and row[:3] == [app, 'stable', 'flathub']]
    require(len(versions) == 1)
    version = versions[0]
else:
    # No-deploy leaves the downloaded commit in the user's OSTree repo.
    home = Path(os.environ.get('XDG_DATA_HOME', Path.home() / '.local/share'))
    store = Path(os.environ.get('FLATPAK_USER_DIR', home / 'flatpak'))
    commit = (store / 'repo/refs/remotes/flathub' / ref).read_text().strip()
    require(re.fullmatch('[0-9a-f]{64}', commit))
    require(commit == flatpak('remote-info', '--user', '--show-commit', 'flathub', ref).strip())
    info = flatpak('remote-info', '--user', 'flathub', ref)
    version = re.search(r'^\s*Version:\s*([0-9.]+)\s*$', info, re.MULTILINE).group(1)
print(json.dumps(version))
