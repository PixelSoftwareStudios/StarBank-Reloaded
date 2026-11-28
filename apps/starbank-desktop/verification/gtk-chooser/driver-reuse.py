#!/usr/bin/env python3
"""App-lifetime display reuse diagnostic. No files selected. Default 20, cap 100 cycles."""
import os
from pathlib import Path
import re
import selectors
import subprocess
import sys
import tempfile
import time

TITLE = 'StarBank GTK reuse chooser'
HOST_TITLE = 'StarBank GTK reuse host'
RESULT_SECONDS = 12
OUTPUT_LIMIT = 4 * 1024 * 1024


def main():
    if len(sys.argv) not in (4, 5) or sys.argv[2] not in ('slash', 'ctrl-l'):
        raise ValueError('Pass executable, slash|ctrl-l, existing output directory, optional cycles (1..100).')
    cycles = int(sys.argv[4]) if len(sys.argv) == 5 else 20
    if not 1 <= cycles <= 100 or (len(sys.argv) == 5 and str(cycles) != sys.argv[4]):
        raise ValueError('Expected canonical cycle count 1..100.')
    if sys.platform != 'linux' or not os.environ.get('DISPLAY') or not os.environ.get('DBUS_SESSION_BUS_ADDRESS'):
        raise ValueError('Use an isolated Linux Xvfb/private DBus session.')
    binary = Path(sys.argv[1]).absolute()
    if binary.is_symlink() or not binary.is_file() or not os.access(binary, os.X_OK):
        raise ValueError('Expected a regular diagnostic executable.')
    output = Path(sys.argv[3]).resolve(strict=True)
    if not output.is_dir():
        raise ValueError('Expected existing output root.')
    run = Path(tempfile.mkdtemp(prefix=f'reuse-{sys.argv[2]}-', dir=output))
    environment = dict(os.environ)
    environment.update(GTK_USE_PORTAL='0', G_DEBUG='fatal-criticals', LC_ALL='C.UTF-8')
    for kind in ('CONFIG', 'CACHE', 'DATA', 'RUNTIME'):
        directory = run / kind.lower()
        directory.mkdir(mode=0o700)
        environment[f'XDG_{kind}_HOME' if kind != 'RUNTIME' else 'XDG_RUNTIME_DIR'] = str(directory)
    print(f'DIAGNOSTIC_EVIDENCE={run}', flush=True)
    with (run / 'events.log').open('xb') as log:
        child = subprocess.Popen([str(binary), sys.argv[2], str(cycles)], cwd=run, env=environment,
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                 stderr=subprocess.STDOUT, bufsize=0)
        selector = selectors.DefaultSelector()
        selector.register(child.stdout, selectors.EVENT_READ)
        pending = b''
        total = 0
        ended = False
        deadline = time.monotonic() + RESULT_SECONDS
        phase = 'initial_host'
        cycle = 0

        def wait_line(prefix):
            nonlocal pending, total, ended
            while True:
                while b'\n' in pending:
                    line, pending = pending.split(b'\n', 1)
                    text = line.decode('utf-8', errors='replace')
                    print(text, flush=True)
                    if text.startswith(prefix):
                        return text
                    if text.startswith('END '):
                        raise RuntimeError(f'Unexpected native termination: {text}')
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
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError('Current cycle deadline expired before input.')
            result = subprocess.run(['xdotool', *args], env=environment, text=True,
                                    capture_output=True, timeout=min(2, remaining), check=True)
            return result.stdout.strip()

        def focused_window(title):
            window = tool('search', '--onlyvisible', '--name', f'^{re.escape(title)}$')
            if not re.fullmatch(r'[0-9]+', window) or tool('getwindowname', window) != title:
                raise RuntimeError('Expected one exact mapped diagnostic window.')
            tool('windowfocus', '--sync', window)
            if tool('getwindowfocus', '-f') != window:
                raise RuntimeError('Expected X focus on the diagnostic window.')
            return window

        def host_action(index, expected_id=None):
            ready = wait_line(f'HOST_READY cycle={index} ')
            if 'same_host=1 default_animations=1' not in ready:
                raise RuntimeError('Host preconditions did not hold.')
            window = focused_window(HOST_TITLE)
            if expected_id is not None and window != expected_id:
                raise RuntimeError('The original host window changed.')
            tool('key', '--clearmodifiers', 'space')
            accepted = wait_line(f'HOST_ACCEPTED cycle={index} ')
            if 'clicks=1 space_press=1 space_release=1 same_host=1' not in accepted:
                raise RuntimeError('Actual host keyboard action was not accepted.')
            return window

        try:
            geometry = tool('getdisplaygeometry')
            if not re.fullmatch(r'[1-9][0-9]* [1-9][0-9]*', geometry):
                raise RuntimeError('Could not establish a live X display geometry.')
            host_id = host_action(0)
            connection = wait_line('CONNECTION_READY ')
            if 'secondary_open_count=1 display_count=2 default_animations=1 isolated_animations=0' not in connection:
                raise RuntimeError('Single retained connection invariant failed.')
            for cycle in range(1, cycles + 1):
                deadline = time.monotonic() + RESULT_SECONDS
                phase = 'chooser_ready'
                ready = wait_line(f'READY_RECENT cycle={cycle} ')
                if 'uri=recent:/// mapped=1 parent_null=0 modal=0 isolated_settings=1 default_animations=1 isolated_animations=0' not in ready:
                    raise RuntimeError('Recent/isolation chooser preconditions failed.')
                focused_window(TITLE)
                phase = 'complete_key'
                tool('key', '--clearmodifiers', 'slash' if sys.argv[2] == 'slash' else 'ctrl+l')
                child.stdin.write(f'RELEASED {cycle}\n'.encode('ascii'))
                child.stdin.flush()
                phase = 'after_release'
                observed = wait_line(f'OBSERVED_AFTER_RELEASE cycle={cycle} ')
                if 'entry_focused=1 mapped=1 editable=1' not in observed or (
                        sys.argv[2] == 'slash' and 'text_kind=slash' not in observed):
                    raise RuntimeError('Location action not accepted.')
                phase = 'cancel'
                tool('key', '--clearmodifiers', 'alt+c')
                response = wait_line(f'RESPONSE cycle={cycle} ')
                if 'count=1 id=-6' not in response:
                    raise RuntimeError('Exactly one real Cancel response required.')
                phase = 'post_cancel_host'
                host_action(cycle, host_id)
                complete = wait_line(f'CYCLE_COMPLETE cycle={cycle} ')
                for proof in ('owned_toplevels=1', 'native_disposed=1', 'chooser_disposed=1',
                              'proxy_disposed=1', 'secondary_open_count=1', 'display_count=2',
                              'default_animations=1', 'isolated_animations=0'):
                    if proof not in complete:
                        raise RuntimeError(f'Missing cycle proof {proof}.')
            phase = 'natural_exit'
            end = wait_line('END ')
            if f'reason=all_cycles_complete cycles_completed={cycles} requested={cycles} failed=0' not in end:
                raise RuntimeError('Not all requested cycles completed naturally.')
            lifetime = wait_line('PROCESS_LIFETIME_END ')
            if 'secondary_open_count=1 explicit_close=0' not in lifetime:
                raise RuntimeError('Declared process-lifetime contract did not hold.')
            status = child.wait(timeout=max(0.1, deadline - time.monotonic()))
            if status != 0:
                raise RuntimeError(f'Native diagnostic exited {status}.')
            for title in (TITLE, HOST_TITLE):
                absent = subprocess.run(['xdotool', 'search', '--name', f'^{re.escape(title)}$'],
                                        env=environment, capture_output=True, timeout=2)
                if absent.returncode != 1 or absent.stdout.strip() or absent.stderr.strip():
                    raise RuntimeError('Owned title absence not established after child reaping.')
                if tool('getdisplaygeometry') != geometry:
                    raise RuntimeError('Live X display did not survive the title-absence check.')
            phase = 'complete'
            print(f'DIAGNOSTIC_COMPLETE cycles={cycles} child_reaped=1 owned_windows_absent=1 connection_lifetime=process', flush=True)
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
                    chunk = os.read(child.stdout.fileno(), min(16 * 1024, OUTPUT_LIMIT - total))
                except BlockingIOError:
                    break
                if not chunk:
                    break
                total += len(chunk)
                log.write(chunk)
                print(chunk.decode('utf-8', errors='replace'), end='', flush=True)
            terminal = f'NATIVE_EXIT cycle={cycle} phase={phase} returncode={child.returncode}\n'
            log.write(terminal.encode('ascii'))
            log.flush()
            print(terminal, end='', flush=True)
            selector.close()
            child.stdin.close()
            child.stdout.close()


if __name__ == '__main__':
    main()
