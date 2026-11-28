#!/usr/bin/env python3
"""Standalone GTK UI diagnostic. Complete shortcut release precedes RELEASED."""
import os
from pathlib import Path
import re
import selectors
import subprocess
import sys
import tempfile
import time

TITLE = 'StarBank GTK chooser diagnostic'
LIMIT_SECONDS = 12
OUTPUT_LIMIT = 256 * 1024


def main():
    if len(sys.argv) != 5 or sys.argv[2] not in ('slash', 'ctrl-l') or sys.argv[3] not in ('default', 'no-animation'):
        raise ValueError('Pass the compiled chooser executable and slash|ctrl-l default|no-animation and an existing output directory.')
    if sys.platform != 'linux' or not os.environ.get('DISPLAY') or not os.environ.get('DBUS_SESSION_BUS_ADDRESS'):
        raise ValueError('Use an isolated Linux Xvfb/private DBus session.')
    binary = Path(sys.argv[1]).absolute()
    if binary.is_symlink() or not binary.is_file() or not os.access(binary, os.X_OK):
        raise ValueError('Expected the owned regular diagnostic executable.')
    task = Path(sys.argv[4]).resolve(strict=True)
    if not task.is_dir():
        raise ValueError('Expected an existing diagnostic output directory.')
    case = sys.argv[2]
    run = Path(tempfile.mkdtemp(prefix=f'run-{case}-{sys.argv[3]}-', dir=task))
    environment = dict(os.environ)
    environment.update(GTK_USE_PORTAL='0', G_DEBUG='fatal-criticals', LC_ALL='C.UTF-8')
    for kind in ('CONFIG', 'CACHE', 'DATA', 'RUNTIME'):
        directory = run / kind.lower()
        directory.mkdir(mode=0o700)
        environment[f'XDG_{kind}_HOME' if kind != 'RUNTIME' else 'XDG_RUNTIME_DIR'] = str(directory)
    # HOME remains inherited and is never reassigned.
    print(f'DIAGNOSTIC_EVIDENCE={run}', flush=True)
    with (run / 'events.log').open('xb') as log:
        child = subprocess.Popen([str(binary), case, sys.argv[3]], cwd=run, env=environment,
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                 stderr=subprocess.STDOUT, bufsize=0)
        selector = selectors.DefaultSelector()
        selector.register(child.stdout, selectors.EVENT_READ)
        pending = b''
        total = 0
        ended = False
        deadline = time.monotonic() + LIMIT_SECONDS

        def wait_line(prefix):
            nonlocal pending, total, ended
            while True:
                while b'\n' in pending:
                    line, pending = pending.split(b'\n', 1)
                    text = line.decode('utf-8', errors='replace')
                    print(text, flush=True)
                    if text.startswith(prefix):
                        return text
                remaining = deadline - time.monotonic()
                if remaining <= 0 or ended:
                    raise RuntimeError(f'Did not observe {prefix}; child={child.poll()}.')
                if not selector.select(remaining):
                    raise TimeoutError(f'Timed out waiting for {prefix}.')
                chunk = os.read(child.stdout.fileno(), 16 * 1024)
                if not chunk:
                    ended = True
                    continue
                total += len(chunk)
                log.write(chunk)
                log.flush()
                if total > OUTPUT_LIMIT:
                    raise RuntimeError('Diagnostic output exceeded its bound.')
                pending += chunk

        def tool(*args):
            result = subprocess.run(['xdotool', *args], env=environment,
                                    text=True, capture_output=True, timeout=2, check=True)
            return result.stdout.strip()

        phase = 'ready'
        try:
            ready = wait_line('READY_RECENT ')
            if 'parent_null=1 modal=0 initial_entry_focused=0' not in ready:
                raise RuntimeError('Native chooser lifecycle did not match baseline.')
            window = tool('search', '--onlyvisible', '--name', f'^{re.escape(TITLE)}$')
            if not re.fullmatch(r'[0-9]+', window):
                raise RuntimeError('Expected one uniquely titled mapped diagnostic window.')
            if tool('getwindowname', window) != TITLE:
                raise RuntimeError('Unexpected chooser title.')
            tool('windowfocus', '--sync', window)
            if tool('getwindowfocus', '-f') != window:
                raise RuntimeError('Diagnostic chooser does not have X focus.')
            shortcut = 'slash' if case == 'slash' else 'ctrl+l'
            phase = 'complete_key'
            print(f'DRIVER_SEND_COMPLETE_KEY {shortcut}', flush=True)
            tool('key', '--clearmodifiers', shortcut)
            # xdotool completed press/release. Native event-after must ALSO see release.
            child.stdin.write(b'RELEASED\n')
            child.stdin.flush()
            phase = 'after_release'
            observed = wait_line('OBSERVED_AFTER_RELEASE ')
            if case == 'slash' and 'text_kind=slash' not in observed:
                raise RuntimeError('Slash did not produce expected Location text.')
            phase = 'cancel'
            print('DRIVER_CANCEL alt+c', flush=True)
            tool('key', '--clearmodifiers', 'alt+c')
            result = wait_line('END ')
            if 'accepted=1 response_count=1 failed=0' not in result:
                raise RuntimeError('Action/response acceptance was not established.')
            status = child.wait(timeout=max(0.1, deadline - time.monotonic()))
            if status != 0:
                raise RuntimeError(f'Diagnostic exited {status}.')
            absent = subprocess.run(['xdotool', 'search', '--onlyvisible', '--name',
                                     f'^{re.escape(TITLE)}$'], env=environment,
                                    capture_output=True, timeout=2)
            if absent.returncode != 1:
                raise RuntimeError('Diagnostic window absence was not established.')
            phase = 'complete'
            print('DIAGNOSTIC_COMPLETE accepted=1 response_count=1 window_absent=1', flush=True)
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=1)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait(timeout=2)
            os.set_blocking(child.stdout.fileno(), False)
            while total < OUTPUT_LIMIT:
                try:
                    remainder = os.read(child.stdout.fileno(), min(16 * 1024, OUTPUT_LIMIT - total))
                except BlockingIOError:
                    break
                if not remainder:
                    break
                total += len(remainder)
                log.write(remainder)
                log.flush()
                print(remainder.decode('utf-8', errors='replace'), end='', flush=True)
            terminal = f'NATIVE_EXIT phase={phase} returncode={child.returncode}\n'
            log.write(terminal.encode('ascii'))
            log.flush()
            print(terminal, end='', flush=True)
            selector.close()
            child.stdin.close()
            child.stdout.close()


if __name__ == '__main__':
    main()
