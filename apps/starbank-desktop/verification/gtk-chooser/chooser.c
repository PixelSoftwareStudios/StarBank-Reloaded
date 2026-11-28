/* Standalone GTK3 UI diagnostic. No file selection or content processing.
 * Public APIs: https://docs.gtk.org/gtk3/class.FileChooserNative.html
 * https://docs.gtk.org/gtk3/method.PlacesSidebar.get_location.html
 * https://docs.gtk.org/gtk3/signal.Widget.event-after.html
 * https://docs.gtk.org/gtk3/method.Container.forall.html
 */
#include <gtk/gtk.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#define TITLE "StarBank GTK chooser diagnostic"
#define DEADLINE_SECONDS 10
#define POLL_MS 10
#define MAX_WIDGETS 4096
#define MAX_DEPTH 64

struct probe {
    GtkFileChooserNative *native;
    GtkWidget *window;
    gboolean slash;
    gboolean ready;
    gboolean released;
    gboolean observed;
    gboolean finished;
    gboolean failed;
    guint responses;
    guint key_presses;
    guint key_releases;
    guint control_releases;
    guint poll_source;
    guint input_source;
    guint deadline_source;
};

struct walk {
    guint nodes;
    guint depth;
    guint recent;
    gboolean exhausted;
};

static void finish(struct probe *probe, gboolean failed, const char *phase)
{
    if (probe->finished) return;
    probe->finished = TRUE;
    probe->failed = failed;
    if (probe->native) {
        gtk_native_dialog_destroy(GTK_NATIVE_DIALOG(probe->native));
        g_clear_object(&probe->native);
    }
    g_clear_object(&probe->window);
    if (!failed && probe->responses != 1) probe->failed = TRUE;
    printf("END phase=%s accepted=%d response_count=%u failed=%d\n",
           phase, probe->observed, probe->responses, probe->failed);
    gtk_main_quit();
}

static void walk_widgets(GtkWidget *widget, gpointer data)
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
        gtk_container_forall(GTK_CONTAINER(widget), walk_widgets, walk);
        walk->depth--;
    }
}

static GtkWidget *find_window(void)
{
    GList *windows = gtk_window_list_toplevels();
    GtkWidget *found = NULL;
    guint matches = 0;
    for (GList *item = windows; item; item = item->next) {
        GtkWidget *widget = item->data;
        if (GTK_IS_WINDOW(widget) && gtk_widget_get_mapped(widget) &&
            gtk_widget_get_realized(widget) &&
            g_strcmp0(gtk_window_get_title(GTK_WINDOW(widget)), TITLE) == 0) {
            found = widget;
            matches++;
        }
    }
    /* No callbacks capable of destroying widgets run during this walk. */
    if (matches == 1) g_object_ref(found); else found = NULL;
    g_list_free(windows);
    return found;
}

static void event_after(GtkWidget *widget, GdkEvent *event, gpointer data)
{
    (void)widget;
    struct probe *probe = data;
    if (!probe->ready || probe->finished ||
        (event->type != GDK_KEY_PRESS && event->type != GDK_KEY_RELEASE)) return;
    guint key = gdk_keyval_to_lower(event->key.keyval);
    if (!probe->slash && event->type == GDK_KEY_RELEASE &&
        (key == GDK_KEY_Control_L || key == GDK_KEY_Control_R)) {
        probe->control_releases++;
        printf("CONTROL_RELEASED count=%u\n", probe->control_releases);
    }
    gboolean relevant = probe->slash ? key == GDK_KEY_slash : key == GDK_KEY_l;
    if (!relevant) return;
    if (event->type == GDK_KEY_PRESS) probe->key_presses++;
    else probe->key_releases++;
    printf("KEY_EVENT type=%s count=%u\n",
           event->type == GDK_KEY_PRESS ? "press" : "release",
           event->type == GDK_KEY_PRESS ? probe->key_presses : probe->key_releases);
}

static gboolean cleanup_response(gpointer data)
{
    struct probe *probe = data;
    gboolean valid = probe->observed && probe->responses == 1;
    finish(probe, !valid, valid ? "cancelled_after_observation" : "unexpected_response");
    return G_SOURCE_REMOVE;
}

static void response(GtkNativeDialog *dialog, gint response_id, gpointer data)
{
    (void)dialog;
    struct probe *probe = data;
    probe->responses++;
    printf("RESPONSE count=%u id=%d\n", probe->responses, response_id);
    if (response_id != GTK_RESPONSE_CANCEL && response_id != GTK_RESPONSE_DELETE_EVENT)
        probe->observed = FALSE;
    g_idle_add(cleanup_response, probe);
}

static gboolean poll_state(gpointer data)
{
    struct probe *probe = data;
    if (probe->finished) return G_SOURCE_REMOVE;
    if (!probe->ready) {
        GtkWidget *window = find_window();
        if (!window) return G_SOURCE_CONTINUE;
        struct walk walk = {0};
        walk_widgets(window, &walk);
        if (walk.exhausted) {
            g_object_unref(window);
            finish(probe, TRUE, "widget_walk_bound");
            return G_SOURCE_REMOVE;
        }
        GtkWidget *focus = gtk_window_get_focus(GTK_WINDOW(window));
        if (walk.recent != 1 || (focus && GTK_IS_ENTRY(focus))) {
            g_object_unref(window);
            return G_SOURCE_CONTINUE;
        }
        probe->window = window;
        g_signal_connect(window, "event-after", G_CALLBACK(event_after), probe);
        probe->ready = TRUE;
        printf("READY_RECENT uri=recent:/// mapped=1 parent_null=%d modal=%d initial_entry_focused=0\n",
               gtk_native_dialog_get_transient_for(GTK_NATIVE_DIALOG(probe->native)) == NULL,
               gtk_native_dialog_get_modal(GTK_NATIVE_DIALOG(probe->native)));
    } else if (probe->released && !probe->observed && probe->key_releases > 0 &&
               (probe->slash || probe->control_releases > 0)) {
        GtkWidget *focus = gtk_window_get_focus(GTK_WINDOW(probe->window));
        if (!focus || !GTK_IS_ENTRY(focus) || !gtk_widget_get_realized(focus) ||
            !gtk_widget_get_mapped(focus) || !gtk_widget_is_sensitive(focus) ||
            !gtk_widget_has_focus(focus) || !gtk_editable_get_editable(GTK_EDITABLE(focus)))
            return G_SOURCE_CONTINUE;
        if (g_strcmp0(gtk_entry_get_placeholder_text(GTK_ENTRY(focus)), "Location") != 0)
            return G_SOURCE_CONTINUE;
        const gchar *text = gtk_entry_get_text(GTK_ENTRY(focus));
        if (probe->slash && g_strcmp0(text, "/") != 0) return G_SOURCE_CONTINUE;
        if (probe->key_presses == 0 || probe->key_releases == 0) return G_SOURCE_CONTINUE;
        probe->observed = TRUE;
        const char *kind = !text[0] ? "empty" : g_strcmp0(text, "/") == 0 ? "slash" : "other";
        printf("OBSERVED_AFTER_RELEASE entry_focused=1 mapped=1 editable=1 text_kind=%s key_presses=%u key_releases=%u\n",
               kind, probe->key_presses, probe->key_releases);
    }
    return G_SOURCE_CONTINUE;
}

static gboolean receive_input(GIOChannel *channel, GIOCondition condition, gpointer data)
{
    struct probe *probe = data;
    if (condition & (G_IO_ERR | G_IO_NVAL)) {
        finish(probe, TRUE, "control_pipe_error");
        return G_SOURCE_REMOVE;
    }
    gchar *line = NULL;
    gsize length = 0;
    GError *error = NULL;
    GIOStatus status = g_io_channel_read_line(channel, &line, &length, NULL, &error);
    if (status == G_IO_STATUS_AGAIN) return G_SOURCE_CONTINUE;
    gboolean valid = status == G_IO_STATUS_NORMAL && length == strlen("RELEASED\n") &&
        strcmp(line, "RELEASED\n") == 0 && probe->ready && !probe->released;
    g_free(line);
    g_clear_error(&error);
    if (!valid) {
        finish(probe, TRUE, "invalid_release_ack");
        return G_SOURCE_REMOVE;
    }
    probe->released = TRUE;
    printf("DRIVER_RELEASE_ACK\n");
    return G_SOURCE_CONTINUE;
}

static gboolean deadline(gpointer data)
{
    finish(data, TRUE, "deadline");
    return G_SOURCE_REMOVE;
}

static gboolean show_native(gpointer data)
{
    struct probe *probe = data;
    probe->native = gtk_file_chooser_native_new(TITLE, NULL,
        GTK_FILE_CHOOSER_ACTION_OPEN, NULL, NULL);
    /* Match RFD's async show-then-response-connect order. No run() nested loop. */
    gtk_native_dialog_show(GTK_NATIVE_DIALOG(probe->native));
    g_signal_connect(probe->native, "response", G_CALLBACK(response), probe);
    printf("SHOWN native_open=1 async=1\n");
    return G_SOURCE_REMOVE;
}

int main(int argc, char **argv)
{
    if (argc != 3 || (strcmp(argv[1], "slash") && strcmp(argv[1], "ctrl-l")) ||
        (strcmp(argv[2], "default") && strcmp(argv[2], "no-animation"))) return 2;
    if (g_strcmp0(g_getenv("GTK_USE_PORTAL"), "0") ||
        g_strcmp0(g_getenv("G_DEBUG"), "fatal-criticals")) return 2;
    setvbuf(stdout, NULL, _IOLBF, 0);
    struct probe probe = {.slash = strcmp(argv[1], "slash") == 0};
    if (!gtk_init_check(NULL, NULL)) return 2;
    GtkSettings *settings = gtk_settings_get_default();
    gboolean before = FALSE, after = FALSE;
    g_object_get(settings, "gtk-enable-animations", &before, NULL);
    if (strcmp(argv[2], "no-animation") == 0)
        g_object_set(settings, "gtk-enable-animations", FALSE, NULL);
    g_object_get(settings, "gtk-enable-animations", &after, NULL);
    printf("ANIMATION_CONTROL mode=%s before=%d after=%d\n", argv[2], before, after);
    printf("START gtk=%u.%u.%u shortcut=%s\n",
           gtk_get_major_version(), gtk_get_minor_version(), gtk_get_micro_version(), argv[1]);
    GIOChannel *input = g_io_channel_unix_new(STDIN_FILENO);
    g_io_channel_set_encoding(input, NULL, NULL);
    g_io_channel_set_flags(input, G_IO_FLAG_NONBLOCK, NULL);
    probe.input_source = g_io_add_watch(input, G_IO_IN | G_IO_HUP | G_IO_ERR | G_IO_NVAL, receive_input, &probe);
    probe.poll_source = g_timeout_add(POLL_MS, poll_state, &probe);
    probe.deadline_source = g_timeout_add_seconds(DEADLINE_SECONDS, deadline, &probe);
    g_idle_add(show_native, &probe);
    gtk_main();
    /* Sources own no independent worker threads; process exit follows this loop. */
    g_io_channel_unref(input);
    return probe.failed ? 1 : 0;
}
