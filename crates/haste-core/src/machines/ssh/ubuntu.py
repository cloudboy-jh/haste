# Invoked with python3 -IBc. Only the selected pane fingerprint arrives on stdin.
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import socket
import stat
import subprocess
import sys
import time

uid = os.geteuid()
proc = Path('/proc')
sock = Path('/tmp/tmux-%d/default' % uid)


def run(*args):
    try:
        return subprocess.check_output(args, stdin=subprocess.DEVNULL,
                                       stderr=subprocess.DEVNULL, timeout=2,
                                       env={'LC_ALL': 'C.UTF-8', 'PATH': '/usr/bin:/bin'})
    except (OSError, subprocess.SubprocessError):
        return b''


def executable(pid):
    path = proc / pid
    if path.stat().st_uid != uid:
        raise PermissionError
    name = os.path.basename(os.readlink(path / 'exe'))
    name.encode('utf-8')
    return name


def fields(pid):
    # comm is parenthesized and may itself contain spaces or parentheses.
    return (proc / pid / 'stat').read_bytes().rsplit(b') ', 1)[1].split()


def tmux(*args):
    return run('/usr/bin/tmux', '-N', '-S', str(sock), *args)


def panes():
    try:
        boot = (proc / 'sys/kernel/random/boot_id').read_text().strip()
        folder = sock.parent.lstat()
        node = sock.lstat()
        if (not stat.S_ISDIR(folder.st_mode) or folder.st_uid != uid or folder.st_mode & 0o077
                or not stat.S_ISSOCK(node.st_mode) or node.st_uid != uid):
            return
    except OSError:
        return
    fmt = '#{pid} #{session_id} #{window_id} #{pane_id} #{pane_pid} #{session_attached}'
    for line in tmux('list-panes', '-a', '-F', fmt).splitlines()[:256]:
        try:
            server, session, window, pane, pid, attached = line.decode('ascii').split()
            session, window, pane = int(session[1:]), int(window[1:]), int(pane[1:])
            if executable(server) != 'tmux':
                continue
            shell = fields(pid)
            foreground = str(int(shell[5]))  # tpgid
            label = executable(foreground)
            identity = [boot, server, int(fields(server)[19]), session, window, pane, pid,
                        int(shell[19]), foreground, int(fields(foreground)[19]), label]
            key = hashlib.sha256(json.dumps(identity).encode()).hexdigest()
            yield dict(id=key, session=session, window=window, pane=pane,
                       label=label, attached=int(attached) > 0)
        except (OSError, IndexError, ValueError):
            continue


def preview(key):
    selected = next((p for p in panes() if p['id'] == key), None)
    if not selected:
        return None
    # No history, escape sequences, alternate buffers or user-provided targets.
    text = tmux('capture-pane', '-p', '-t', '%' + str(selected['pane']))
    if not text or len(text) > 65536 or selected not in panes():
        return None
    return dict(selected, text=text.decode('utf-8', 'replace'))


def cpu():
    values = list(map(int, (proc / 'stat').open().readline().split()[1:9]))
    return sum(values), values[3] + values[4]


def inspect(include_tmux):
    total, idle = cpu()
    memory = {line.split(':')[0]: int(line.split()[1])
              for line in (proc / 'meminfo').read_text().splitlines()}
    disk = shutil.disk_usage('/')
    names = set()
    for path in proc.iterdir():
        if path.name.isdecimal() and int(path.name) != os.getpid():
            try:
                names.add(executable(path.name))
            except (OSError, UnicodeError):
                pass
    services = run('/usr/bin/systemctl', 'list-units', '--type=service', '--state=running',
                   '--no-legend', '--no-pager', '--plain').decode('utf-8', 'replace')
    network = []
    for interface in Path('/sys/class/net').iterdir():
        try:
            if interface.name != 'lo' and (interface / 'operstate').read_text().strip() == 'up':
                network.append(os.fsencode(interface.name).decode('utf-8', 'replace'))
        except OSError:
            pass
    time.sleep(.15)
    end, end_idle = cpu()
    release = Path('/etc/os-release').read_text().splitlines()
    os_name = next((s[12:].strip('"') for s in release if s.startswith('PRETTY_NAME=')), 'Ubuntu')
    description = f"{os_name} · {len(os.sched_getaffinity(0))} vCPU · {memory['MemTotal'] / 1048576:.1f} GB"
    return dict(name=socket.gethostname(), description=description, processes=sorted(names)[:1024], apps=[],
                services=[s.split()[0] for s in services.splitlines() if s.strip()][:256],
                network=network[:64], panes=list(panes()) if include_tmux else [],
                memory=round(100 * (1 - memory['MemAvailable'] / memory['MemTotal'])),
                disk=round(100 * disk.used / disk.total),
                cpu=round(100 * (1 - (end_idle - idle) / (end - total))) if end > total else None)


def compi(pane=None):
    cli = Path('/usr/bin/compi')
    try:
        node = cli.lstat()
        if not stat.S_ISREG(node.st_mode) or node.st_uid or node.st_mode & 0o022:
            return None
        args = ['--pane', pane, 'pane', 'capture', '--scope', 'screen', '--format', 'text'] if pane else ['pane', 'list']
        result = subprocess.check_output([str(cli), '--instance', '', '--json', *args],
                                         stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                         timeout=2, env={'HOME': os.environ['HOME'], 'PATH': '/usr/bin:/bin',
                                                         'LC_ALL': 'C.UTF-8'})
        if len(result) <= 262144:
            return result.decode('utf-8')
    except (OSError, UnicodeError, subprocess.SubprocessError):
        return None


key = sys.stdin.readline(132).strip()
if key.startswith('inspect:'):
    result = inspect(':t' in key)
    result['before'] = compi() if key.endswith('c') else None
elif key == 'list':
    result = dict(before=compi())
elif key.startswith('c:') and re.fullmatch('[a-zA-Z0-9][a-zA-Z0-9_-]{0,127}', key[2:]):
    result = dict(before=compi(), capture=compi(key[2:]), after=compi())
else:
    result = preview(key)
print(json.dumps(result))
