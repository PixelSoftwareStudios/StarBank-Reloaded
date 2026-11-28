# Standalone GTK chooser diagnostic

Optional investigation fixture for the ordinary-keyboard failure tracked in
[Linux verification](../../../../docs/verification/LINUX_EXTERNAL_SIGNING.md#standalone-ordinary-keyboard-diagnostic).
This is not a passing CI gate or a product workaround. It opens only a native
chooser, observes its public widget state and cancels; it never selects a file.

`chooser.c` uses a single GTK main loop and an idle-created Native OPEN chooser
with no parent, default nonmodal behavior and no initial folder/name. This matches
the fallback construction and async show/response-connect order in the pinned
RFD adapter, rather than reproducing the complete Tao/RFD lifecycle.

`driver.py` requires Linux, Xvfb and a private D-Bus session. It waits for the
mapped chooser's Recent location (`recent:///`), requires focus to start outside
an entry, then sends one **complete** Slash or Ctrl+L key command. No observer
holds a key down while waiting for the Location entry. Both the driver release
acknowledgement and GTK's processed key-release event must precede entry
inspection. Ctrl+L also requires the Control release. Acceptance requires the
mapped, focused, sensitive, editable Location entry; Slash additionally requires
exact `/` text. Real Alt+C must deliver exactly one response, followed by normal
exit and window absence. A timeout or forced cleanup is failure.

The `no-animation` arm changes `gtk-enable-animations` **only in this isolated
chooser process**, before creating the dialog. Inspect the logged before/after
values: mode names alone do not establish a valid comparison. GTK settings are
screen-scoped, so this is not a per-dialog remedy for the desktop app.
[Settings API](https://docs.gtk.org/gtk3/class.Settings.html) ·
[Widget settings scope](https://docs.gtk.org/gtk3/method.Widget.get_settings.html)

## Headless reproduction

From this directory, build the diagnostic environment. The Dockerfile pins the
Ubuntu image digest and GTK package version; transitive apt packages are not a
fully pinned environment. No repository files or personal directories need to
be mounted into the container beyond this diagnostic directory.

```sh
docker build --iidfile /tmp/starbank-gtk-probe-image.id .
docker run --rm --network none \
  --mount "type=bind,source=$(pwd),target=/source,readonly" \
  --entrypoint /bin/sh "$(cat /tmp/starbank-gtk-probe-image.id)" -ceu '
    ulimit -c 0
    task=$(mktemp -d /tmp/starbank-gtk-chooser.XXXXXXXX)
    cc -std=c11 -Wall -Wextra -Wpedantic -Werror /source/chooser.c \
      -o "$task/chooser" $(pkg-config --cflags --libs gtk+-3.0)
    result=0
    for iteration in 1 2 3; do
      for mode in default no-animation; do
        for shortcut in slash ctrl-l; do
          echo "CASE iteration=$iteration mode=$mode shortcut=$shortcut"
          if xvfb-run -a --server-args="-screen 0 1280x900x24" \
            dbus-run-session -- python3 /source/driver.py \
            "$task/chooser" "$shortcut" "$mode" "$task"; then
            echo CASE_PASS
          else
            result=$?
            echo "CASE_FAIL status=$result"
          fi
        done
      done
    done
    exit "$result"
  '
```

Capture stdout/stderr before the container is removed when retaining evidence.
An overall nonzero status is expected when any default arm reproduces the fault;
it does not convert a failed UI action into a passing test. Native exit codes and
the reached driver phase are logged even if a GTK abort closes the control pipe.
The native deadline is 10 seconds, result observation uses a 12-second deadline,
individual external commands have 2-second limits, and child cleanup is bounded
separately. The driver uses fresh output/XDG directories and never reassigns
HOME. It neither suppresses criticals nor changes host settings.

## Recorded local observations

On 2026-11-28, native arm64 Ubuntu 24.04 in Docker Desktop, GTK 3.24.41
(`3.24.41-4ubuntu1.3`), GLib `2.80.0-6ubuntu3.10`, Python 3.12.3, Xvfb
1280×900×24, container UID 0, `GTK_USE_PORTAL=0`, `G_DEBUG=fatal-criticals`:

| Run                                       | Default Slash | Default Ctrl+L | No-animation Slash | No-animation Ctrl+L |
| ----------------------------------------- | ------------- | -------------- | ------------------ | ------------------- |
| Initial baseline, before control arm      | 0/1           | 1/1            | Not run            | Not run             |
| First animation comparison                | 3/3           | 0/3            | 3/3                | 3/3                 |
| Maintained fixture, explicit exit logging | 2/3           | 0/3            | 3/3                | 3/3                 |

Counts are accepted actions / attempts. Every rejected default attempt emitted
`gtk_widget_event: assertion 'WIDGET_REALIZED_FOR_EVENT (widget, event)' failed`.
In the maintained-fixture run all four rejected children exited with `-5`
(SIGTRAP); all eight accepted children exited with zero after response count one
and window absence. Readbacks were `1 → 1` in default arms and `1 → 0` in the
disabled arms. [Selected event transcript](observations.log)

The environment reported an unavailable `org.a11y.Bus` service; it used direct
public GTK observation, not AT-SPI. These observations establish reproduction
without the editor and support an animation-related transition hypothesis.
They do not establish the precise internal cause, exclude other causes in the
installed app, qualify portals/other GTK versions/non-root sessions, or prove
ordinary keyboard timing fixed. The earlier opposite shortcut outcomes also
prevent labeling either shortcut inherently safe or uniquely broken.

A source-only follow-up found the same reveal-before-entry ordering in
[GTK 3.24.52](https://github.com/GNOME/gtk/blob/6a0b360d473f7c546314738c0c8dd9829eb9d3c2/gtk/gtkfilechooserwidget.c#L2919-L2972)
and immediate focus plus sensitive-widget event dispatch in the pinned
`gtk-3-24` branch revision `11ba24a1`:
[focus](https://github.com/GNOME/gtk/blob/11ba24a1f643447d98c09cf71dfe5be305d94733/gtk/gtkfilechooserwidget.c#L2570-L2594),
[dispatch](https://github.com/GNOME/gtk/blob/11ba24a1f643447d98c09cf71dfe5be305d94733/gtk/gtkwindow.c#L7731-L7753).
These selected paths do not establish a supported upstream fix or runtime
behavior in a newer GTK version; those versions were not executed here.

## Process-lifetime X11 display reuse

`chooser-reuse.c` opens a second X11 connection to the same X server once and
keeps it for the lifetime of the diagnostic process. The second connection has
its own GDK screen and GTK settings. The fixture disables animations there and
checks that the default screen keeps animations enabled. Each new Native OPEN
chooser uses a hidden, unrealized parent on the second screen. The driver sends
the complete shortcut, waits for GTK to process its release, and checks the
Location entry before cancelling with Alt+C. It then sends Space to the same
mapped host on the default screen and requires one click and a processed release.

Reuse the diagnostic image built above from this directory. Each shortcut runs
in a fresh Xvfb and D-Bus session. Capture stdout and stderr to retain the full
cycle results.

```sh
docker run --rm --network none \
  --mount "type=bind,source=$(pwd),target=/source,readonly" \
  --entrypoint /bin/sh "$(cat /tmp/starbank-gtk-probe-image.id)" -ceu '
    ulimit -c 0
    task=$(mktemp -d /tmp/starbank-gtk-reuse.XXXXXXXX)
    cc -std=c11 -Wall -Wextra -Wpedantic -Werror /source/chooser-reuse.c \
      -o "$task/chooser" $(pkg-config --cflags --libs gtk+-3.0)
    for shortcut in slash ctrl-l; do
      echo "CASE contract=app-lifetime-reuse shortcut=$shortcut requested=100"
      xvfb-run -a --server-args="-screen 0 1280x900x24" \
        dbus-run-session -- python3 /source/driver-reuse.py \
        "$task/chooser" "$shortcut" "$task" 100
      echo CASE_PASS
    done
  '
```

The 2026-11-28 native arm64 run in the same GTK 3.24.41 / Xvfb environment
completed **100/100 Slash cycles and 100/100 Ctrl+L cycles**. Each child
accepted 101 host keyboard actions, including the initial check, and exited
normally. Every post-cycle sample showed one secondary connection opened, two
registered displays, 13 open file descriptors, two GTK top-level windows and
one visible owned window, the host. Weak reference notifications recorded
disposal of the native chooser, its GTK window and its hidden parent in every
cycle. After both children were reaped, neither diagnostic title was present
on its still-responsive X server. [Selected event transcript](reuse-observations.log)

Earlier explicit-close experiments remain failures. After using the isolated
chooser, all six per-dialog close attempts reached Location and Cancel and then
aborted in `gdk_display_close` with a GLib-GObject invalid NULL pointer critical.
A separate attempt that held screen and settings references through close
also aborted inside that call. All six attempts that first exercised a host on
the default connection passed that initial host action and still aborted at
close. Bare display, settings and hidden-parent controls without a Native
chooser closed successfully both before the GTK main loop and from its idle
callback. The reuse fixture leaves connection teardown to process exit and
never calls `gdk_display_close`.

These are standalone X11 fallback observations. The run did not exercise the
installed app, the portal backend, Wayland or any file selection. The sampled
descriptor and window counts cover these two runs. Disposal notifications
record the disposal stage of GObject teardown.
They do not prove full finalization or absence of retained GTK caches. RSS
increased from 87,367,680 to 88,313,856 bytes in the Slash process and from
87,220,224 to 87,678,976 bytes in the Ctrl+L process. These whole-process
observations do not establish a leak-free process or the product memory budget.
