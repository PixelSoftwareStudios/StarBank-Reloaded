/* NEW contract: one X11 connection owned for this process lifetime, never per-dialog closed.
 * No file selection/content work. Only public GTK/GDK APIs and /proc/self/fd counting.
 */
#define _POSIX_C_SOURCE 200809L
#include <gtk/gtk.h>
#include <gdk/gdkx.h>
#include <dirent.h>
#include <errno.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define TITLE "StarBank GTK reuse chooser"
#define HOST_TITLE "StarBank GTK reuse host"
#define PROXY_TITLE "StarBank GTK reuse proxy"
#define DEFAULT_CYCLES 20
#define MAX_CYCLES 100
#define PHASE_SECONDS 10
#define POLL_MS 10
#define MAX_WIDGETS 4096
#define MAX_DEPTH 64

enum phase { PRE_HOST, CHOOSER, POST_HOST, DONE };
struct probe {
    GdkDisplay *original, *isolated;
    GdkScreen *original_screen, *isolated_screen;
    GtkSettings *original_settings, *isolated_settings;
    GtkWidget *host, *button, *proxy, *chooser_window;
    GtkFileChooserNative *native;
    enum phase phase;
    gint64 deadline;
    guint cycles, cycle, opens, responses;
    guint clicks, space_presses, space_releases;
    guint key_presses, key_releases, control_releases;
    gboolean slash, ready, released, observed, health_ready, failed;
    gboolean native_disposed, chooser_disposed, proxy_disposed;
};
struct walk { guint nodes, depth, recent; gboolean exhausted; };
static gboolean show_cycle(gpointer data);

static gboolean default_valid(struct probe *p)
{
    gboolean enabled = FALSE;
    if (!p->original || gdk_display_is_closed(p->original) ||
        gdk_display_get_default() != p->original ||
        gdk_display_get_default_screen(p->original) != p->original_screen ||
        gtk_settings_get_default() != p->original_settings) return FALSE;
    g_object_get(p->original_settings, "gtk-enable-animations", &enabled, NULL);
    return enabled;
}

static gboolean displays_valid(struct probe *p)
{
    if (!default_valid(p) || !p->isolated || p->opens != 1 ||
        gdk_display_is_closed(p->isolated)) return FALSE;
    gboolean isolated_animations = TRUE;
    g_object_get(p->isolated_settings, "gtk-enable-animations", &isolated_animations, NULL);
    GSList *list = gdk_display_manager_list_displays(gdk_display_manager_get());
    guint count = g_slist_length(list), original_count = 0, isolated_count = 0;
    for (GSList *item = list; item; item = item->next) {
        original_count += item->data == p->original;
        isolated_count += item->data == p->isolated;
    }
    g_slist_free(list);
    return !isolated_animations && count == 2 && original_count == 1 && isolated_count == 1;
}

static void disposed(gpointer data, GObject *object)
{
    (void)object;
    *(gboolean *)data = TRUE;
}

static void destroy_dialog(struct probe *p)
{
    if (p->native) {
        gtk_native_dialog_destroy(GTK_NATIVE_DIALOG(p->native));
        g_clear_object(&p->native);
    }
    g_clear_object(&p->chooser_window);
    if (p->proxy) {
        gtk_widget_destroy(p->proxy);
        g_clear_object(&p->proxy);
    }
}

static void finish(struct probe *p, gboolean failed, const char *reason)
{
    if (p->phase == DONE) return;
    p->failed = failed;
    p->phase = DONE;
    destroy_dialog(p);
    if (p->host) {
        gtk_widget_destroy(p->host);
        g_clear_object(&p->host);
        p->button = NULL;
    }
    printf("END reason=%s cycles_completed=%u requested=%u failed=%d\n",
           reason, failed ? p->cycle - (p->cycle > 0) : p->cycle, p->cycles, failed);
    printf("PROCESS_LIFETIME_END secondary_open_count=%u explicit_close=0\n", p->opens);
    /* App-lifetime display/screen/settings roots intentionally survive until process exit.
     * This is NOT a successful per-dialog-close experiment. OS process termination owns
     * connection release. Every per-dialog object and the visible host are destroyed.
     */
    gtk_main_quit();
}

static gboolean open_once(struct probe *p)
{
    GSList *before = gdk_display_manager_list_displays(gdk_display_manager_get());
    gboolean one = g_slist_length(before) == 1;
    g_slist_free(before);
    if (!one || p->isolated || p->opens || !default_valid(p) || !GDK_IS_X11_DISPLAY(p->original))
        return FALSE;
    GdkDisplay *opened = gdk_display_open(gdk_display_get_name(p->original));
    if (!opened) return FALSE;
    p->opens++;
    p->isolated = g_object_ref(opened);
    p->isolated_screen = g_object_ref(gdk_display_get_default_screen(opened));
    p->isolated_settings = g_object_ref(gtk_settings_get_for_screen(p->isolated_screen));
    if (opened == p->original || !GDK_IS_X11_DISPLAY(opened) ||
        G_OBJECT_TYPE(opened) != G_OBJECT_TYPE(p->original) ||
        p->isolated_screen == p->original_screen ||
        p->isolated_settings == p->original_settings || !default_valid(p)) return FALSE;
    gboolean before_animation = FALSE;
    g_object_get(p->isolated_settings, "gtk-enable-animations", &before_animation, NULL);
    if (!before_animation) return FALSE;
    g_object_set(p->isolated_settings, "gtk-enable-animations", FALSE, NULL);
    if (!displays_valid(p)) return FALSE;
    printf("CONNECTION_READY secondary_open_count=1 display_count=2 default_animations=1 isolated_animations=0 distinct_display_screen_settings=1\n");
    return TRUE;
}

static void widget_walk(GtkWidget *widget, gpointer data)
{
    struct walk *walk = data;
    if (walk->exhausted) return;
    if (++walk->nodes > MAX_WIDGETS || walk->depth > MAX_DEPTH) {
        walk->exhausted = TRUE;
        return;
    }
    if (GTK_IS_PLACES_SIDEBAR(widget) && gtk_widget_get_mapped(widget) &&
        gtk_widget_get_realized(widget)) {
        GFile *location = gtk_places_sidebar_get_location(GTK_PLACES_SIDEBAR(widget));
        if (location) {
            gchar *uri = g_file_get_uri(location);
            if (g_strcmp0(uri, "recent:///") == 0) walk->recent++;
            g_free(uri);
            g_object_unref(location);
        }
    }
    if (GTK_IS_CONTAINER(widget)) {
        walk->depth++;
        gtk_container_forall(GTK_CONTAINER(widget), widget_walk, walk);
        walk->depth--;
    }
}

static GtkWidget *find_chooser(void)
{
    GList *list = gtk_window_list_toplevels();
    GtkWidget *found = NULL;
    guint count = 0;
    for (GList *item = list; item; item = item->next) {
        GtkWidget *widget = item->data;
        if (gtk_widget_get_mapped(widget) && gtk_widget_get_realized(widget) &&
            g_strcmp0(gtk_window_get_title(GTK_WINDOW(widget)), TITLE) == 0) {
            found = widget;
            count++;
        }
    }
    if (count == 1) g_object_ref(found); else found = NULL;
    g_list_free(list);
    return found;
}

static void chooser_event(GtkWidget *widget, GdkEvent *event, gpointer data)
{
    (void)widget;
    struct probe *p = data;
    if (p->phase != CHOOSER || !p->ready ||
        (event->type != GDK_KEY_PRESS && event->type != GDK_KEY_RELEASE)) return;
    guint key = gdk_keyval_to_lower(event->key.keyval);
    if (!p->slash && event->type == GDK_KEY_RELEASE &&
        (key == GDK_KEY_Control_L || key == GDK_KEY_Control_R)) p->control_releases++;
    if (!(p->slash ? key == GDK_KEY_slash : key == GDK_KEY_l)) return;
    if (event->type == GDK_KEY_PRESS) p->key_presses++; else p->key_releases++;
    printf("CHOOSER_KEY cycle=%u type=%s\n", p->cycle,
           event->type == GDK_KEY_PRESS ? "press" : "release");
}

static void host_event(GtkWidget *widget, GdkEvent *event, gpointer data)
{
    (void)widget;
    struct probe *p = data;
    if ((p->phase != PRE_HOST && p->phase != POST_HOST) ||
        (event->type != GDK_KEY_PRESS && event->type != GDK_KEY_RELEASE) ||
        event->key.keyval != GDK_KEY_space) return;
    if (event->type == GDK_KEY_PRESS) p->space_presses++; else p->space_releases++;
    printf("HOST_KEY cycle=%u type=%s\n", p->cycle,
           event->type == GDK_KEY_PRESS ? "press" : "release");
}

static void clicked(GtkButton *button, gpointer data)
{
    (void)button;
    struct probe *p = data;
    if (p->phase == PRE_HOST || p->phase == POST_HOST) p->clicks++;
    printf("HOST_CLICK cycle=%u count=%u\n", p->cycle, p->clicks);
}

static gboolean cleanup_response(gpointer data)
{
    struct probe *p = data;
    if (p->phase != CHOOSER || !p->observed || p->responses != 1) {
        finish(p, TRUE, "unexpected_response");
        return G_SOURCE_REMOVE;
    }
    destroy_dialog(p);
    p->phase = POST_HOST;
    p->health_ready = FALSE;
    p->clicks = p->space_presses = p->space_releases = 0;
    printf("DIALOG_RELEASED cycle=%u\n", p->cycle);
    return G_SOURCE_REMOVE;
}

static void response(GtkNativeDialog *dialog, gint id, gpointer data)
{
    (void)dialog;
    struct probe *p = data;
    p->responses++;
    printf("RESPONSE cycle=%u count=%u id=%d\n", p->cycle, p->responses, id);
    if (id != GTK_RESPONSE_CANCEL && id != GTK_RESPONSE_DELETE_EVENT) p->observed = FALSE;
    g_idle_add(cleanup_response, p);
}

static gboolean show_cycle(gpointer data)
{
    struct probe *p = data;
    if (!displays_valid(p) || p->native || p->proxy || p->chooser_window) {
        finish(p, TRUE, "cycle_admission");
        return G_SOURCE_REMOVE;
    }
    p->phase = CHOOSER;
    p->deadline = g_get_monotonic_time() + PHASE_SECONDS * G_USEC_PER_SEC;
    p->ready = p->released = p->observed = FALSE;
    p->native_disposed = p->chooser_disposed = p->proxy_disposed = FALSE;
    p->responses = p->key_presses = p->key_releases = p->control_releases = 0;
    p->proxy = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    g_object_ref(p->proxy);
    gtk_window_set_title(GTK_WINDOW(p->proxy), PROXY_TITLE);
    gtk_window_set_screen(GTK_WINDOW(p->proxy), p->isolated_screen);
    g_object_weak_ref(G_OBJECT(p->proxy), disposed, &p->proxy_disposed);
    if (gtk_widget_get_visible(p->proxy) || gtk_widget_get_realized(p->proxy) ||
        gtk_widget_get_screen(p->proxy) != p->isolated_screen) {
        finish(p, TRUE, "proxy_state");
        return G_SOURCE_REMOVE;
    }
    p->native = gtk_file_chooser_native_new(TITLE, GTK_WINDOW(p->proxy),
        GTK_FILE_CHOOSER_ACTION_OPEN, NULL, NULL);
    g_object_weak_ref(G_OBJECT(p->native), disposed, &p->native_disposed);
    gtk_native_dialog_show(GTK_NATIVE_DIALOG(p->native));
    g_signal_connect(p->native, "response", G_CALLBACK(response), p);
    printf("CYCLE_BEGIN cycle=%u\n", p->cycle);
    return G_SOURCE_REMOVE;
}

static gboolean resources(struct probe *p)
{
    DIR *directory = opendir("/proc/self/fd");
    if (!directory) return FALSE;
    guint fd_count = 0;
    errno = 0;
    for (struct dirent *entry; (entry = readdir(directory)); ) {
        if (!strcmp(entry->d_name, ".") || !strcmp(entry->d_name, "..")) continue;
        char *end = NULL;
        long number = strtol(entry->d_name, &end, 10);
        if (!end || *end || number < 0) { closedir(directory); return FALSE; }
        if (number != dirfd(directory)) fd_count++;
    }
    int error = errno;
    closedir(directory);
    if (error) return FALSE;
    FILE *statm = fopen("/proc/self/statm", "r");
    if (!statm) return FALSE;
    unsigned long virtual_pages = 0, resident_pages = 0;
    int fields = fscanf(statm, "%lu %lu", &virtual_pages, &resident_pages);
    int close_status = fclose(statm);
    long page_size = sysconf(_SC_PAGESIZE);
    if (fields != 2 || close_status || page_size <= 0 || resident_pages > virtual_pages ||
        virtual_pages > ULLONG_MAX / (unsigned long long)page_size) return FALSE;
    unsigned long long rss_bytes = resident_pages * (unsigned long long)page_size;
    unsigned long long vm_bytes = virtual_pages * (unsigned long long)page_size;
    GList *list = gtk_window_list_toplevels();
    guint total = g_list_length(list), visible = 0, owned = 0;
    gboolean valid = TRUE;
    for (GList *item = list; item; item = item->next) {
        GtkWidget *widget = item->data;
        const char *title = gtk_window_get_title(GTK_WINDOW(widget));
        if (gtk_widget_get_visible(widget)) visible++;
        if (g_strcmp0(title, TITLE) == 0 || g_strcmp0(title, HOST_TITLE) == 0 ||
            g_strcmp0(title, PROXY_TITLE) == 0) {
            owned++;
            if (widget != p->host || !gtk_widget_get_mapped(widget)) valid = FALSE;
        }
    }
    g_list_free(list);
    if (!valid || owned != 1 || !displays_valid(p)) return FALSE;
    printf("CYCLE_COMPLETE cycle=%u fd_count=%u rss_bytes=%llu vm_bytes=%llu public_toplevels=%u visible_toplevels=%u owned_toplevels=%u native_disposed=1 chooser_disposed=1 proxy_disposed=1 secondary_open_count=1 display_count=2 default_animations=1 isolated_animations=0\n",
           p->cycle, fd_count, rss_bytes, vm_bytes, total, visible, owned);
    return TRUE;
}

static gboolean poll_state(gpointer data)
{
    struct probe *p = data;
    if (p->phase == DONE) return G_SOURCE_REMOVE;
    if (g_get_monotonic_time() >= p->deadline || !default_valid(p) ||
        (p->isolated && !displays_valid(p))) {
        finish(p, TRUE, "deadline_or_display_invariant");
        return G_SOURCE_REMOVE;
    }
    if (p->phase == PRE_HOST || p->phase == POST_HOST) {
        if (p->phase == POST_HOST && (!p->native_disposed || !p->chooser_disposed || !p->proxy_disposed))
            return G_SOURCE_CONTINUE;
        if (!p->health_ready && gtk_widget_get_mapped(p->host) &&
            gtk_widget_get_mapped(p->button) && gtk_window_get_focus(GTK_WINDOW(p->host)) == p->button &&
            gtk_widget_get_settings(p->host) == p->original_settings) {
            p->health_ready = TRUE;
            printf("HOST_READY cycle=%u same_host=1 default_animations=1\n", p->cycle);
        }
        if (p->health_ready && p->clicks == 1 && p->space_presses > 0 && p->space_releases > 0 &&
            gtk_widget_has_focus(p->button)) {
            printf("HOST_ACCEPTED cycle=%u clicks=1 space_press=1 space_release=1 same_host=1\n", p->cycle);
            if (p->phase == PRE_HOST) {
                if (!open_once(p)) { finish(p, TRUE, "connection_setup"); return G_SOURCE_REMOVE; }
                p->cycle = 1;
            } else {
                if (!resources(p)) { finish(p, TRUE, "resource_observation"); return G_SOURCE_REMOVE; }
                if (p->cycle == p->cycles) {
                    finish(p, FALSE, "all_cycles_complete");
                    return G_SOURCE_REMOVE;
                }
                p->cycle++;
            }
            p->phase = CHOOSER;
            p->deadline = g_get_monotonic_time() + PHASE_SECONDS * G_USEC_PER_SEC;
            g_idle_add(show_cycle, p);
            return G_SOURCE_CONTINUE;
        }
        if (p->clicks > 1) { finish(p, TRUE, "duplicate_host_click"); return G_SOURCE_REMOVE; }
        return G_SOURCE_CONTINUE;
    }
    if (!p->ready) {
        GtkWidget *window = find_chooser();
        if (!window) return G_SOURCE_CONTINUE;
        GtkSettings *actual = gtk_widget_get_settings(window);
        gboolean animations = TRUE;
        g_object_get(actual, "gtk-enable-animations", &animations, NULL);
        if (gtk_widget_get_display(window) != p->isolated || gtk_widget_get_screen(window) != p->isolated_screen ||
            actual != p->isolated_settings || animations || gtk_widget_get_visible(p->proxy) ||
            gtk_widget_get_realized(p->proxy) || gtk_native_dialog_get_modal(GTK_NATIVE_DIALOG(p->native)) ||
            gtk_native_dialog_get_transient_for(GTK_NATIVE_DIALOG(p->native)) != GTK_WINDOW(p->proxy)) {
            g_object_unref(window); finish(p, TRUE, "actual_chooser_not_isolated"); return G_SOURCE_REMOVE;
        }
        struct walk walk = {0};
        widget_walk(window, &walk);
        GtkWidget *focus = gtk_window_get_focus(GTK_WINDOW(window));
        if (walk.exhausted) { g_object_unref(window); finish(p, TRUE, "walk_bound"); return G_SOURCE_REMOVE; }
        if (walk.recent != 1 || (focus && GTK_IS_ENTRY(focus))) { g_object_unref(window); return G_SOURCE_CONTINUE; }
        p->chooser_window = window;
        g_object_weak_ref(G_OBJECT(window), disposed, &p->chooser_disposed);
        g_signal_connect(window, "event-after", G_CALLBACK(chooser_event), p);
        p->ready = TRUE;
        printf("READY_RECENT cycle=%u uri=recent:/// mapped=1 parent_null=0 modal=0 isolated_settings=1 default_animations=1 isolated_animations=0\n", p->cycle);
    } else if (p->released && !p->observed && p->key_releases && (p->slash || p->control_releases)) {
        GtkWidget *entry = gtk_window_get_focus(GTK_WINDOW(p->chooser_window));
        if (!entry || !GTK_IS_ENTRY(entry) || !gtk_widget_get_realized(entry) || !gtk_widget_get_mapped(entry) ||
            !gtk_widget_has_focus(entry) || !gtk_widget_is_sensitive(entry) ||
            !gtk_editable_get_editable(GTK_EDITABLE(entry)) ||
            g_strcmp0(gtk_entry_get_placeholder_text(GTK_ENTRY(entry)), "Location")) return G_SOURCE_CONTINUE;
        const char *text = gtk_entry_get_text(GTK_ENTRY(entry));
        if ((p->slash && g_strcmp0(text, "/")) || !p->key_presses) return G_SOURCE_CONTINUE;
        p->observed = TRUE;
        printf("OBSERVED_AFTER_RELEASE cycle=%u entry_focused=1 mapped=1 editable=1 text_kind=%s key_presses=%u key_releases=%u control_releases=%u\n", p->cycle,
               !text[0] ? "empty" : !strcmp(text, "/") ? "slash" : "other",
               p->key_presses, p->key_releases, p->control_releases);
    }
    return G_SOURCE_CONTINUE;
}

static gboolean receive_input(GIOChannel *channel, GIOCondition condition, gpointer data)
{
    struct probe *p = data;
    gchar *line = NULL;
    gsize length = 0;
    GError *error = NULL;
    if (condition & (G_IO_ERR | G_IO_NVAL)) { finish(p, TRUE, "pipe_error"); return G_SOURCE_REMOVE; }
    GIOStatus status = g_io_channel_read_line(channel, &line, &length, NULL, &error);
    if (status == G_IO_STATUS_AGAIN) return G_SOURCE_CONTINUE;
    char expected[32];
    g_snprintf(expected, sizeof expected, "RELEASED %u\n", p->cycle);
    gboolean valid = status == G_IO_STATUS_NORMAL && p->phase == CHOOSER && p->ready && !p->released &&
        length == strlen(expected) && strcmp(line, expected) == 0;
    g_free(line); g_clear_error(&error);
    if (!valid) { finish(p, TRUE, "release_ack"); return G_SOURCE_REMOVE; }
    p->released = TRUE;
    printf("DRIVER_RELEASE_ACK cycle=%u\n", p->cycle);
    return G_SOURCE_CONTINUE;
}

int main(int argc, char **argv)
{
    if (argc < 2 || argc > 3 || (strcmp(argv[1], "slash") && strcmp(argv[1], "ctrl-l"))) return 2;
    char *end = NULL;
    long cycles = argc == 3 ? strtol(argv[2], &end, 10) : DEFAULT_CYCLES;
    if ((argc == 3 && (!argv[2][0] || *end)) || cycles < 1 || cycles > MAX_CYCLES) return 2;
    if (g_strcmp0(g_getenv("GTK_USE_PORTAL"), "0") || g_strcmp0(g_getenv("G_DEBUG"), "fatal-criticals")) return 2;
    setvbuf(stdout, NULL, _IOLBF, 0);
    struct probe p = {.slash = !strcmp(argv[1], "slash"), .cycles = (guint)cycles, .phase = PRE_HOST};
    if (!gtk_init_check(NULL, NULL)) return 2;
    p.original = g_object_ref(gdk_display_get_default());
    p.original_screen = g_object_ref(gdk_display_get_default_screen(p.original));
    p.original_settings = g_object_ref(gtk_settings_get_default());
    if (!default_valid(&p) || !GDK_IS_X11_DISPLAY(p.original)) return 2;
    p.host = gtk_window_new(GTK_WINDOW_TOPLEVEL); g_object_ref(p.host);
    gtk_window_set_title(GTK_WINDOW(p.host), HOST_TITLE);
    p.button = gtk_button_new_with_label("Verify default display");
    gtk_container_add(GTK_CONTAINER(p.host), p.button);
    g_signal_connect(p.host, "event-after", G_CALLBACK(host_event), &p);
    g_signal_connect(p.button, "clicked", G_CALLBACK(clicked), &p);
    gtk_widget_show_all(p.host); gtk_widget_grab_focus(p.button);
    p.deadline = g_get_monotonic_time() + PHASE_SECONDS * G_USEC_PER_SEC;
    GIOChannel *input = g_io_channel_unix_new(STDIN_FILENO);
    g_io_channel_set_encoding(input, NULL, NULL); g_io_channel_set_flags(input, G_IO_FLAG_NONBLOCK, NULL);
    g_io_add_watch(input, G_IO_IN | G_IO_HUP | G_IO_ERR | G_IO_NVAL, receive_input, &p);
    g_timeout_add(POLL_MS, poll_state, &p);
    printf("START contract=app_lifetime_reused_display shortcut=%s cycles=%u gtk=%u.%u.%u\n",
           argv[1], p.cycles, gtk_get_major_version(), gtk_get_minor_version(), gtk_get_micro_version());
    gtk_main();
    g_io_channel_unref(input);
    return p.failed ? 1 : 0;
}
