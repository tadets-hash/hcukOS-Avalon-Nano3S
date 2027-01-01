/*
 * hcukOS Avalon Nano 3S - 240x240 round LCD (LVGL 8.3.5).
 * Layout per Albireo DESIGN-SPEC-NANO3S.md (NerdQX hcukOS LCD styling,
 * safe content circle R 108). Pages: boot splash, stats, mode, 4-pool
 * live split, best shares & odds, network, clock, chips (optional),
 * paused banner, possible-block / new-best and fault alerts.
 *
 * Data sources (tmpfs): /tmp/hcukos_status.txt (written by mujina-minerd),
 * /tmp/nano3s_live.txt, /tmp/fb_page (front button), /tmp/fan_status.
 * Custom splash logo: /data/userconfig/hcukos-lcd-logo.565a (never /mntapp).
 *
 * Designed, directed, and hardware-tested by @HashChaserUK - Built with Grok Bot
 * SPDX-License-Identifier: GPL-3.0-or-later
 */
#include "lvgl.h"
#include "hc_lcd.h"

#include <ctype.h>
#include <fcntl.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#define W 240
#define H 240

extern const lv_img_dsc_t hc_logo_default;
LV_FONT_DECLARE(hc_font_orb15);
LV_FONT_DECLARE(hc_font_orb19);
LV_FONT_DECLARE(hc_font_orb20);
LV_FONT_DECLARE(hc_font_orb21);
LV_FONT_DECLARE(hc_font_orb23);
LV_FONT_DECLARE(hc_font_orb24);
LV_FONT_DECLARE(hc_font_orb32);
LV_FONT_DECLARE(hc_font_orb36);
LV_FONT_DECLARE(hc_font_orb50);
LV_FONT_DECLARE(hc_font_raj10);
LV_FONT_DECLARE(hc_font_raj11);
LV_FONT_DECLARE(hc_font_raj12);
LV_FONT_DECLARE(hc_font_raj13);
LV_FONT_DECLARE(hc_font_raj14);
LV_FONT_DECLARE(hc_font_raj15);
LV_FONT_DECLARE(hc_font_raj16);

static const char *STATUS_FILE = "/tmp/hcukos_status.txt";
static const char *WAKE_FILE = "/tmp/hcukos_lcd_wake";
static const char *DARK_FILE = "/tmp/hcukos_lcd_dark";
static const char *PAGE_FILE = "/tmp/fb_page";
static const char *LIVE_FILE = "/tmp/nano3s_live.txt";
static const char *FAN_FILE = "/tmp/fan_status";
static const char *BUTTON_FILE = "/tmp/hcukos_button";
static const char *LOGO_FILE = "/data/userconfig/hcukos-lcd-logo.565a";

/* ---------------------------------------------------------------- kv */
#define KV_MAX 96
static char kv_buf[8192];
static struct { const char *k, *v; } kv[KV_MAX];
static int kv_n;

static void kv_load(const char *path) {
    kv_n = 0;
    FILE *f = fopen(path, "r");
    if (!f) return;
    size_t n = fread(kv_buf, 1, sizeof kv_buf - 1, f);
    fclose(f);
    kv_buf[n] = 0;
    char *line = kv_buf;
    while (line < kv_buf + n && kv_n < KV_MAX) {
        char *nl = strchr(line, '\n');
        if (nl) *nl = 0;
        char *eq = strchr(line, '=');
        if (eq) {
            *eq = 0;
            kv[kv_n].k = line;
            kv[kv_n].v = eq + 1;
            kv_n++;
        }
        if (!nl) break;
        line = nl + 1;
    }
}

static const char *kvs(const char *k, const char *def) {
    for (int i = 0; i < kv_n; i++)
        if (strcmp(kv[i].k, k) == 0) return kv[i].v;
    return def;
}
static double kvd(const char *k, double def) {
    const char *v = kvs(k, NULL);
    return (v && *v) ? atof(v) : def;
}
static long kvl(const char *k, long def) {
    const char *v = kvs(k, NULL);
    return (v && *v) ? atol(v) : def;
}

static void read_small(const char *path, char *out, size_t cap) {
    out[0] = 0;
    FILE *f = fopen(path, "r");
    if (!f) return;
    if (fgets(out, cap, f)) out[strcspn(out, "\r\n")] = 0;
    fclose(f);
}

/* ---------------------------------------------------------------- theme */
typedef struct {
    uint32_t bg, surface, primary, accent, gold, gold_hi, text, muted, ok, backup, danger, idle, track, line;
} theme_t;

static const theme_t THEMES[4] = {
    /* hcukos: hcukOS Dark Navy (default) */
    {0x031736, 0x0b1f3f, 0xf6f5f5, 0xf26a1b, 0xd3a049, 0xe7c27a, 0xf6f5f5, 0xa3b2cc, 0x1ed07a, 0xd3a049, 0xe04848, 0x7a8599, 0x16294a, 0x284573},
    /* cyan: hcukOS Navy / Cyan */
    {0x0a101d, 0x101b30, 0x38bdf8, 0xf7931a, 0xf59e0b, 0xf7c65a, 0xf8fafc, 0x8fa3c4, 0x34d399, 0xe7c27a, 0xff5a4f, 0x9aa7bd, 0x1b2a44, 0x1f3b5c},
    /* amber: Stealth Amber / Night */
    {0x000000, 0x14100a, 0xf0dcb0, 0xd9a441, 0xd9a441, 0xe0b15a, 0xf0dcb0, 0xa08a62, 0xb9a25a, 0xe0b15a, 0xe0604a, 0x7d6c4e, 0x241c10, 0x3a2c16},
    /* cyber: Cyberpunk Neon */
    {0x080414, 0x120a24, 0x00f0ff, 0xff2a85, 0xffe14d, 0xffe97f, 0xece6ff, 0xa998cf, 0x2bff88, 0xffe14d, 0xff2e6e, 0x8b7bb0, 0x241647, 0x37206b},
};
static theme_t T = {0x031736, 0x0b1f3f, 0xf6f5f5, 0xf26a1b, 0xd3a049, 0xe7c27a, 0xf6f5f5, 0xa3b2cc, 0x1ed07a, 0xd3a049, 0xe04848, 0x7a8599, 0x16294a, 0x284573};
static const uint32_t SPLIT[4] = {0xF26A1B, 0xD3A049, 0x4F8FD8, 0x3FB98A};
#define HDR_DIM 0x5a6b8c

static lv_color_t C(uint32_t c) { return lv_color_hex(c); }

/* ---------------------------------------------------------------- draw helpers */
static lv_obj_t *scr;

static lv_obj_t *rect(int x, int y, int w, int h, uint32_t fill, int radius) {
    lv_obj_t *o = lv_obj_create(scr);
    lv_obj_remove_style_all(o);
    lv_obj_set_pos(o, x, y);
    lv_obj_set_size(o, w, h);
    lv_obj_set_style_bg_color(o, C(fill), 0);
    lv_obj_set_style_bg_opa(o, LV_OPA_COVER, 0);
    lv_obj_set_style_radius(o, radius, 0);
    lv_obj_clear_flag(o, LV_OBJ_FLAG_SCROLLABLE | LV_OBJ_FLAG_CLICKABLE);
    return o;
}

static lv_obj_t *panel(int x, int y, int w, int h, uint32_t border, int hero) {
    lv_obj_t *o = rect(x, y, w, h, T.surface, 6);
    lv_obj_set_style_border_color(o, C(border), 0);
    lv_obj_set_style_border_width(o, 1, 0);
    lv_obj_set_style_border_opa(o, LV_OPA_COVER, 0);
    if (hero) {
        /* NerdQX panel signature: small orange corner ticks */
        const int L = 7;
        int pts[4][2] = {{2, 2}, {w - 2 - L, 2}, {2, h - 4}, {w - 2 - L, h - 4}};
        for (int i = 0; i < 4; i++) {
            lv_obj_t *t = rect(x + pts[i][0], y + pts[i][1], L, 2, T.accent, 0);
            (void)t;
        }
        int vp[4][2] = {{2, 2}, {w - 4, 2}, {2, h - 2 - L}, {w - 4, h - 2 - L}};
        for (int i = 0; i < 4; i++) rect(x + vp[i][0], y + vp[i][1], 2, L, T.accent, 0);
    }
    return o;
}

static lv_obj_t *label(int x, int y, int w, const char *txt, const lv_font_t *f, uint32_t col, lv_text_align_t al) {
    lv_obj_t *l = lv_label_create(scr);
    lv_obj_set_pos(l, x, y);
    if (w > 0) {
        lv_obj_set_width(l, w);
        lv_obj_set_height(l, lv_font_get_line_height(f));
        lv_label_set_long_mode(l, LV_LABEL_LONG_DOT);
    }
    lv_obj_set_style_text_font(l, f, 0);
    lv_obj_set_style_text_color(l, C(col), 0);
    lv_obj_set_style_text_align(l, al, 0);
    lv_label_set_text(l, txt);
    return l;
}
static lv_obj_t *lab(int x, int y, const char *txt, const lv_font_t *f, uint32_t col) {
    return label(x, y, 0, txt, f, col, LV_TEXT_ALIGN_LEFT);
}
static lv_obj_t *center(int y, const char *txt, const lv_font_t *f, uint32_t col) {
    return label(0, y, W, txt, f, col, LV_TEXT_ALIGN_CENTER);
}
static int text_w(const char *txt, const lv_font_t *f, int spacing) {
    return lv_txt_get_width(txt, strlen(txt), f, spacing, LV_TEXT_FLAG_NONE);
}

static lv_obj_t *dot(int x, int y, int d, uint32_t col) {
    return rect(x, y, d, d, col, LV_RADIUS_CIRCLE);
}

static lv_obj_t *arc(int r, int width, uint32_t col, int start, int end);
static lv_obj_t *arc_at(int cx, int cy, int r, int width, uint32_t col, int start, int end) {
    lv_obj_t *a = arc(r, width, col, start, end);
    lv_obj_set_pos(a, cx - r - width / 2, cy - r - width / 2);
    return a;
}
static lv_obj_t *arc(int r, int width, uint32_t col, int start, int end) {
    lv_obj_t *a = lv_arc_create(scr);
    lv_obj_remove_style_all(a);
    lv_obj_set_size(a, 2 * r + width, 2 * r + width);
    lv_obj_set_pos(a, 120 - r - width / 2, 120 - r - width / 2);
    lv_arc_set_bg_angles(a, start, end);
    lv_arc_set_angles(a, 0, 0);
    lv_obj_set_style_arc_color(a, C(col), LV_PART_MAIN);
    lv_obj_set_style_arc_width(a, width, LV_PART_MAIN);
    lv_obj_set_style_arc_opa(a, LV_OPA_COVER, LV_PART_MAIN);
    lv_obj_set_style_arc_rounded(a, false, LV_PART_MAIN);
    lv_obj_set_style_arc_opa(a, LV_OPA_TRANSP, LV_PART_INDICATOR);
    lv_obj_remove_style(a, NULL, LV_PART_KNOB);
    lv_obj_clear_flag(a, LV_OBJ_FLAG_CLICKABLE);
    return a;
}

static lv_obj_t *ring(int r, int width, uint32_t col) {
    lv_obj_t *o = lv_obj_create(scr);
    lv_obj_remove_style_all(o);
    lv_obj_set_size(o, 2 * r, 2 * r);
    lv_obj_set_pos(o, 120 - r, 120 - r);
    lv_obj_set_style_radius(o, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_border_color(o, C(col), 0);
    lv_obj_set_style_border_width(o, width, 0);
    lv_obj_set_style_border_opa(o, LV_OPA_COVER, 0);
    lv_obj_set_style_bg_opa(o, LV_OPA_TRANSP, 0);
    lv_obj_clear_flag(o, LV_OBJ_FLAG_SCROLLABLE | LV_OBJ_FLAG_CLICKABLE);
    return o;
}

/* header "hcukOS  TITLE" centred at y 39 */
static void header(const char *title) {
    int w1 = text_w("hcuk", &hc_font_raj13, 0);
    int w2 = text_w("OS", &hc_font_raj13, 0);
    int w3 = text_w(title, &hc_font_raj13, 2);
    int total = w1 + w2 + 7 + w3;
    int x = 120 - total / 2;
    lab(x, 36, "hcuk", &hc_font_raj13, T.text);
    lab(x + w1, 36, "OS", &hc_font_raj13, T.accent);
    lv_obj_t *t = lab(x + w1 + w2 + 7, 36, title, &hc_font_raj13, HDR_DIM);
    lv_obj_set_style_text_letter_space(t, 2, 0);
}

/* ---------------------------------------------------------------- state */
typedef struct {
    char ip[40], host[64], ths[16], pw[16], acc[16], rej[16], mode[32], letter[4];
    char pool[48], coin[12], best_s[16], best_a[16], alert[12], recheck[16], profile[32];
    char pstate[4][16], pcoin[4][8], pname[4][24];
    int pshare[4], pconf[4], pbackup[4];
    int paused, blocks, pending;
    char odds[24];
    long toffset;
    char tz[32];
    /* lcd settings */
    char theme[16], pages[128];
    int dwell, carousel, rotation, brightness, show_logo, dots, clock24, splash_carousel;
    int splash_secs;
    char fan[8], rssi[12], ssid[40], temp[8];
    char chip_temps[128];
    /* hcukOS power/sleep settings + fault */
    int timeout_min, quiet, wake_block, wake_best;
    char quiet_mode[8], fault[12];
    double voltage;
    long fan_rpm;
} st_t;
static st_t S;

static void cp(char *dst, size_t n, const char *src) {
    snprintf(dst, n, "%s", src ? src : "");
}

static void fmt_comma(long v, char *out, size_t n) {
    char tmp[24];
    snprintf(tmp, sizeof tmp, "%ld", v);
    int len = strlen(tmp), o = 0;
    for (int i = 0; i < len && o < (int)n - 1; i++) {
        out[o++] = tmp[i];
        int rem = len - i - 1;
        if (rem > 0 && rem % 3 == 0 && o < (int)n - 1) out[o++] = ',';
    }
    out[o] = 0;
}

static void load_state(void) {
    kv_load(STATUS_FILE);
    cp(S.ip, sizeof S.ip, kvs("ip", ""));
    cp(S.host, sizeof S.host, kvs("hostname", ""));
    cp(S.ths, sizeof S.ths, kvs("ths", "0.00"));
    cp(S.pw, sizeof S.pw, kvs("power_w", "-"));
    cp(S.acc, sizeof S.acc, kvs("accepted", "0"));
    cp(S.rej, sizeof S.rej, kvs("rejected", "0"));
    cp(S.mode, sizeof S.mode, kvs("mode", "Off"));
    cp(S.letter, sizeof S.letter, kvs("mode_letter", "-"));
    cp(S.pool, sizeof S.pool, kvs("active_pool", "-"));
    cp(S.coin, sizeof S.coin, kvs("active_coin", ""));
    cp(S.best_s, sizeof S.best_s, kvs("best_session", "0"));
    cp(S.best_a, sizeof S.best_a, kvs("best_all", "0"));
    cp(S.alert, sizeof S.alert, kvs("alert", ""));
    cp(S.profile, sizeof S.profile, kvs("profile", "BASE"));
    long rc = kvl("recheck_secs", -1);
    if (rc >= 0) snprintf(S.recheck, sizeof S.recheck, "%ld:%02ld", rc / 60, rc % 60);
    else S.recheck[0] = 0;
    for (int i = 0; i < 4; i++) {
        char k[16];
        snprintf(k, sizeof k, "p%d_state", i);
        cp(S.pstate[i], 16, kvs(k, "idle"));
        snprintf(k, sizeof k, "p%d_coin", i);
        cp(S.pcoin[i], 8, kvs(k, ""));
        snprintf(k, sizeof k, "p%d_name", i);
        cp(S.pname[i], 24, kvs(k, ""));
        snprintf(k, sizeof k, "p%d_share", i);
        S.pshare[i] = (int)kvl(k, 0);
        snprintf(k, sizeof k, "p%d_conf", i);
        S.pconf[i] = (int)kvl(k, 0);
        snprintf(k, sizeof k, "p%d_backup", i);
        S.pbackup[i] = (int)kvl(k, 0);
    }
    S.paused = (int)kvl("paused", 0);
    S.blocks = (int)kvl("blocks_found", 0);
    S.pending = (int)kvl("blocks_pending", 0);
    cp(S.odds, sizeof S.odds, kvs("odds_day", ""));
    S.toffset = kvl("time_offset", 0);
    cp(S.tz, sizeof S.tz, kvs("tz", "Europe/London"));
    cp(S.theme, sizeof S.theme, kvs("lcd_theme", "hcukos"));
    cp(S.pages, sizeof S.pages, kvs("lcd_pages", "stats,mode,split,best,network,clock"));
    S.dwell = (int)kvl("lcd_dwell", 10);
    if (S.dwell < 3) S.dwell = 3;
    S.carousel = (int)kvl("lcd_carousel", 1);
    S.rotation = (int)kvl("lcd_rotation", 0);
    S.brightness = (int)kvl("lcd_brightness", 80);
    S.show_logo = (int)kvl("lcd_show_logo", 1);
    S.dots = (int)kvl("lcd_dots", 1);
    S.timeout_min = (int)kvl("lcd_timeout_min", 0);
    S.quiet = (int)kvl("lcd_quiet", 0);
    cp(S.quiet_mode, sizeof S.quiet_mode, kvs("lcd_quiet_mode", "off"));
    S.wake_block = (int)kvl("lcd_wake_block", 1);
    S.wake_best = (int)kvl("lcd_wake_best", 1); /* beta.9: new personal best wakes the LCD by default */
    cp(S.fault, sizeof S.fault, kvs("fault", ""));
    S.clock24 = (int)kvl("lcd_clock24", 1);
    S.splash_carousel = (int)kvl("lcd_splash_carousel", 0);
    S.splash_secs = (int)kvl("lcd_splash_secs", 4);
    int ti = 0;
    if (!strcmp(S.theme, "cyan")) ti = 1;
    else if (!strcmp(S.theme, "amber")) ti = 2;
    else if (!strcmp(S.theme, "cyber")) ti = 3;
    T = THEMES[ti];

    kv_load(LIVE_FILE);
    cp(S.chip_temps, sizeof S.chip_temps, kvs("chip_temps", ""));
    snprintf(S.temp, sizeof S.temp, "%.0f", kvd("temp_avg", 0));
    if (!kvs("temp_avg", "")[0]) S.temp[0] = 0;
    if (!strcmp(S.pw, "-") || !S.pw[0]) cp(S.pw, sizeof S.pw, kvs("power_w", "-"));
    kv_load(FAN_FILE);
    cp(S.fan, sizeof S.fan, kvs("duty", ""));
    S.fan_rpm = kvl("rpm", -1);

    /* wifi: parse real RSSI dBm from /proc/net/wireless level column (3rd field after ':'), fallback to iw */
    S.rssi[0] = 0; S.ssid[0] = 0;
    FILE *f = fopen("/proc/net/wireless", "r");
    if (f) {
        char line[200];
        int ln = 0;
        while (fgets(line, sizeof line, f)) {
            if (++ln >= 3) {
                char *p = strchr(line, ':');
                if (p) {
                    float w_link = 0.0f, w_level = 0.0f;
                    if (sscanf(p + 1, "%*x %f %f", &w_link, &w_level) == 2) {
                        int dbm = (int)w_level;
                        if (dbm > 0 && dbm <= 255) dbm -= 256;
                        if (dbm < 0 && dbm >= -120) {
                            snprintf(S.rssi, sizeof S.rssi, "%d", dbm);
                            break;
                        }
                    }
                }
            }
        }
        fclose(f);
    }
    if (!S.rssi[0]) {
        FILE *iw = popen("iw dev wlan0 link 2>/dev/null", "r");
        if (iw) {
            char line[200];
            while (fgets(line, sizeof line, iw)) {
                char *sp = strstr(line, "signal:");
                if (sp) {
                    int dbm = atoi(sp + 7);
                    if (dbm < 0 && dbm >= -120) {
                        snprintf(S.rssi, sizeof S.rssi, "%d", dbm);
                        break;
                    }
                }
            }
            pclose(iw);
        }
    }
    f = fopen("/data/userconfig/wpa_supplicant.conf", "r");
    if (f) {
        char line[200];
        while (fgets(line, sizeof line, f)) {
            char *p = strstr(line, "ssid=");
            if (p && (p == line || isspace((unsigned char)p[-1]))) {
                p += 5;
                if (*p == '"') p++;
                cp(S.ssid, sizeof S.ssid, p);
                char *q = strchr(S.ssid, '"');
                if (q) *q = 0;
                S.ssid[strcspn(S.ssid, "\r\n")] = 0;
                break;
            }
        }
        fclose(f);
    }
}

/* ---------------------------------------------------------------- status words */
static const char *state_word(const char *s) {
    if (!strcmp(s, "online") || !strcmp(s, "primary")) return "Online";
    if (!strcmp(s, "on_backup") || !strcmp(s, "backup")) return "Backup";
    if (!strcmp(s, "redistributed")) return "Redist.";
    if (!strcmp(s, "connecting")) return "Connecting";
    if (!strcmp(s, "offline")) return "Offline";
    return "Idle";
}
static uint32_t state_col(const char *s) {
    if (!strcmp(s, "online") || !strcmp(s, "primary")) return T.ok;
    if (!strcmp(s, "on_backup") || !strcmp(s, "backup")) return T.backup;
    if (!strcmp(s, "redistributed")) return 0xf26a1b;
    if (!strcmp(s, "offline")) return T.danger;
    if (!strcmp(s, "connecting")) return T.muted;
    return T.idle;
}

static void pool_display_name(int i, char *out, size_t n) {
    if (S.pname[i][0]) cp(out, n, S.pname[i]);
    else snprintf(out, n, "Pool %d", i + 1);
}

static int active_slot(void) {
    /* "P2 ..." or "P2 BACKUP" */
    if (S.pool[0] == 'P' && S.pool[1] >= '1' && S.pool[1] <= '4') return S.pool[1] - '1';
    return -1;
}

static int any_pool_degraded(void) {
    for (int i = 0; i < 4; i++)
        if (!strcmp(S.pstate[i], "on_backup") || !strcmp(S.pstate[i], "redistributed") || !strcmp(S.pstate[i], "offline")) return 1;
    return 0;
}

/* ---------------------------------------------------------------- pages list */
#define MAXPG 9
static char pages[MAXPG][12];
static int npages;

static void build_pages(void) {
    npages = 0;
    char buf[128];
    cp(buf, sizeof buf, S.pages);
    char *save = NULL;
    for (char *p = strtok_r(buf, ",", &save); p && npages < MAXPG; p = strtok_r(NULL, ",", &save)) {
        while (*p == ' ') p++;
        cp(pages[npages++], 12, p);
    }
    if (S.splash_carousel && npages < MAXPG) cp(pages[npages++], 12, "splash");
    if (npages == 0) cp(pages[npages++], 12, "stats");
}

static int page_index(const char *name) {
    for (int i = 0; i < npages; i++)
        if (!strcmp(pages[i], name)) return i;
    return -1;
}

/* ---------------------------------------------------------------- logo */
static uint8_t *logo_buf = NULL;
static lv_img_dsc_t logo_dsc;
static time_t logo_mtime = 0;
static int logo_custom = 0;

static void logo_reload(void) {
    struct stat sb;
    if (stat(LOGO_FILE, &sb) != 0) {
        if (logo_custom) { logo_custom = 0; logo_mtime = 0; }
        return;
    }
    if (logo_custom && sb.st_mtime == logo_mtime) return;
    FILE *f = fopen(LOGO_FILE, "rb");
    if (!f) return;
    uint8_t hdr[9];
    if (fread(hdr, 1, 9, f) == 9 && !memcmp(hdr, "HCLG", 4)) {
        int w = hdr[4] | (hdr[5] << 8), h = hdr[6] | (hdr[7] << 8);
        int alpha = hdr[8] & 1;
        size_t n = (size_t)w * h * (alpha ? 3 : 2);
        if (w > 0 && h > 0 && w <= 200 && h <= 200) {
            uint8_t *b = realloc(logo_buf, n + (alpha ? 0 : (size_t)w * h));
            if (b) {
                logo_buf = b;
                size_t got = fread(logo_buf, 1, n, f);
                if (got == n) {
                    if (!alpha) memset(logo_buf + (size_t)w * h * 2, 0xff, (size_t)w * h);
                    logo_dsc.header.cf = LV_IMG_CF_TRUE_COLOR_ALPHA;
                    logo_dsc.header.always_zero = 0;
                    logo_dsc.header.reserved = 0;
                    logo_dsc.header.w = w;
                    logo_dsc.header.h = h;
                    logo_dsc.data_size = (size_t)w * h * 3;
                    logo_dsc.data = logo_buf;
                    logo_custom = 1;
                    logo_mtime = sb.st_mtime;
                }
            }
        }
    }
    fclose(f);
}

/* ---------------------------------------------------------------- screens */
static void draw_dots(int y, int active) {
    if (!S.dots || npages <= 1) return;
    int gap = 10;
    int x0 = 120 - (npages - 1) * gap / 2;
    for (int i = 0; i < npages; i++) dot(x0 + i * gap - 2, y - 2, 5, i == active ? T.accent : T.line);
}

static void page_splash(void) {
    arc(115, 3, T.accent, 90, 270);
    arc(115, 3, T.gold, 270, 450);
    ring(115, 2, T.line);
    logo_reload();
    if (S.show_logo) {
        const lv_img_dsc_t *img = logo_custom ? &logo_dsc : &hc_logo_default;
        lv_obj_t *im = lv_img_create(scr);
        lv_img_set_src(im, img);
        /* fit inside 156x64 box (custom) / 146 wide (default), keep aspect */
        int bw = logo_custom ? 156 : 146, bh = 64;
        int zw = 256 * bw / img->header.w;
        int zh = 256 * bh / img->header.h;
        int z = zw < zh ? zw : zh;
        if (!logo_custom) z = 256 * 146 / img->header.w;
        if (z > 256) z = 256;
        lv_img_set_zoom(im, z);
        int dw = img->header.w * z / 256, dh = img->header.h * z / 256;
        /* lv_img zoom is drawn around the pivot (centre) but position is the unscaled box */
        lv_obj_set_pos(im, 120 - img->header.w / 2, 48 + (41 - (int)img->header.h) / 2);
        (void)dw; (void)dh;
    }
    rect(72, 101, 96, 1, T.gold, 0);
    lv_obj_t *sv = center(110, "SORTEM VENOR", &hc_font_raj12, T.gold);
    lv_obj_set_style_text_letter_space(sv, 3, 0);
    int w1 = text_w("hcuk", &hc_font_orb32, 0), w2 = text_w("OS", &hc_font_orb32, 0);
    int x = 120 - (w1 + w2) / 2;
    lab(x, 132, "hcuk", &hc_font_orb32, T.text);
    lab(x + w1, 132, "OS", &hc_font_orb32, T.accent);
    const char *pill = "AVALON NANO 3S";
    int pw = text_w(pill, &hc_font_raj12, 1) + 22;
    lv_obj_t *p = rect(120 - pw / 2, 174, pw, 19, T.bg, 9);
    lv_obj_set_style_border_color(p, C(T.gold), 0);
    lv_obj_set_style_border_width(p, 1, 0);
    lv_obj_t *pl = center(176, pill, &hc_font_raj12, T.gold);
    lv_obj_set_style_text_letter_space(pl, 1, 0);
    center(196, "hcukOS v0.1.0-beta.11", &hc_font_raj11, T.muted);
    /* beta.9: upstream shout-out on the start-up screen (decided 30 Dec 20:04) */
    center(212, "powered by Mujina", &hc_font_raj11, T.muted);
}

static void chip(int x, int y, int w, int h, uint32_t border) {
    lv_obj_t *o = rect(x, y, w, h, T.surface, 5);
    lv_obj_set_style_border_color(o, C(border), 0);
    lv_obj_set_style_border_width(o, 1, 0);
}

static void kv_inline(int x, int y, const char *k, const char *v, const lv_font_t *f, uint32_t kc, uint32_t vc) {
    lv_obj_t *a = lab(x, y, k, f, kc);
    lv_obj_update_layout(a);
    lab(x + lv_obj_get_width(a) + 4, y, v, f, vc);
}

static void page_stats(int idx) {
    header("STATS");
    /* IP pill: 3-4 px gap below the header (Albireo padding polish) */
    chip(62, 55, 116, 17, T.accent);
    {
        char ip[48];
        snprintf(ip, sizeof ip, "%s", S.ip[0] ? S.ip : "...connecting");
        int kw = text_w("IP", &hc_font_raj13, 0), vw = text_w(ip, &hc_font_raj13, 0);
        int x = 120 - (kw + 4 + vw) / 2;
        lab(x, 56, "IP", &hc_font_raj13, T.gold);
        lab(x + kw + 4, 56, ip, &hc_font_raj13, T.text);
    }
    panel(40, 76, 160, 56, T.accent, 1);
    lab(48, 78, "TOTAL HASHRATE", &hc_font_raj11, T.gold);
    lv_obj_t *hv = lab(48, 90, S.ths, &hc_font_orb36, T.primary);
    lv_obj_update_layout(hv);
    lab(48 + lv_obj_get_width(hv) + 6, 108, "TH/s", &hc_font_raj15, T.gold);
    /* mode badge */
    if (S.letter[0] && S.letter[0] != '-') {
        lv_obj_t *b = rect(172, 82, 20, 18, T.accent, 4);
        (void)b;
        label(172, 82, 20, S.letter, &hc_font_orb15, T.bg, LV_TEXT_ALIGN_CENTER);
    }
    chip(36, 136, 68, 21, T.line);
    {
        char pw[24];
        snprintf(pw, sizeof pw, "%s%s", S.pw, strcmp(S.pw, "-") ? "W" : "");
        kv_inline(42, 138, "PWR", pw, &hc_font_raj13, T.gold, T.text);
    }
    chip(108, 136, 96, 21, T.line);
    {
        char sh[40];
        snprintf(sh, sizeof sh, "%s/%s", S.acc, S.rej);
        kv_inline(114, 138, "SHARES", sh, &hc_font_raj13, T.gold, T.text);
    }
    chip(40, 160, 160, 21, T.line);
    {
        int a = active_slot();
        char txt[64], nm[24];
        const char *state = "offline";
        if (a >= 0) {
            pool_display_name(a, nm, sizeof nm);
            state = S.pstate[a];
            snprintf(txt, sizeof txt, "P%d %s", a + 1, nm);
        } else {
            snprintf(txt, sizeof txt, "none");
            state = "offline";
        }
        const char *word = !strcmp(state, "on_backup") ? "Backup" : !strcmp(state, "online") ? "Online" : state_word(state);
        if (a >= 0) {
            /* keep clear of the status dot/word on the right */
            {
                int avail = (166 - text_w(word, &hc_font_raj12, 0) - 2 - 6) - 84;
                size_t L = strlen(txt);
                while (L > 4 && text_w(txt, &hc_font_raj12, 0) > avail) txt[--L] = 0;
            }
        }
        uint32_t col = state_col(state);
        lab(46, 162, "POOL", &hc_font_raj13, T.gold);
        int ww = text_w(word, &hc_font_raj12, 0);
        lab(84, 163, txt, &hc_font_raj12, T.text);
        dot(166 - ww - 2, 168, 6, col);
        lab(196 - ww - 2, 163, word, &hc_font_raj12, col);
    }
    {
        char f[80], bd[20];
        cp(bd, sizeof bd, S.best_a);
        char temp[16];
        cp(temp, sizeof temp, S.temp[0] ? S.temp : "-");
        /* degree sign via UTF-8 */
        char g[96];
        snprintf(g, sizeof g, "ASIC %s\xC2\xB0""C \xC2\xB7 FAN %s%s \xC2\xB7 BD %s", temp, S.fan[0] ? S.fan : "-", S.fan[0] ? "%" : "", bd);
        center(186, g, &hc_font_raj12, T.muted);
    }
    draw_dots(214, idx);
}

static uint32_t now_ms(void);
static void page_mode(int idx) {
    header("MODE");
    const char *L[3] = {"L", "M", "H"};
    int x0 = 52, wseg = 45;
    int pulse_outline = 0;
    {
        struct stat lb;
        if (stat("/tmp/hcukos_level", &lb) == 0 && time(NULL) - lb.st_mtime <= 1) {
            pulse_outline = ((now_ms() / 300) % 2) == 1;
        }
    }
    for (int i = 0; i < 3; i++) {
        int active = S.letter[0] == L[i][0];
        if (active && pulse_outline) active = 0;
        lv_obj_t *s = rect(x0 + i * wseg, 54, wseg - 1, 28, active ? T.accent : T.surface, 5);
        lv_obj_set_style_border_color(s, C(active ? T.accent : T.line), 0);
        lv_obj_set_style_border_width(s, 1, 0);
        label(x0 + i * wseg, 55, wseg - 1, L[i], &hc_font_orb24, active ? T.bg : T.muted, LV_TEXT_ALIGN_CENTER);
    }
    {
        char cap[48];
        const char *lvl = S.letter[0] == 'L' ? "LOW \xC2\xB7 210-270 MHz" : S.letter[0] == 'M' ? "MED \xC2\xB7 338-398 MHz" : S.letter[0] == 'H' ? "HIGH \xC2\xB7 420-480 MHz" : "MANUAL";
        snprintf(cap, sizeof cap, "%s", lvl);
        /* long-press confirmation: "LEVEL -> M" for 3 s after a button change */
        struct stat lb;
        int level_evt = 0;
        char ltr = 0;
        if (stat("/tmp/hcukos_level", &lb) == 0 && time(NULL) - lb.st_mtime <= 3) {
            FILE *lf = fopen("/tmp/hcukos_level", "r");
            if (lf) { ltr = (char)fgetc(lf); fclose(lf); }
            if (ltr == 'L' || ltr == 'M' || ltr == 'H') {
                snprintf(cap, sizeof cap, "LEVEL -> %c", ltr);
                level_evt = 1;
            }
        }
        center(86, cap, level_evt ? &hc_font_raj13 : &hc_font_raj11, level_evt ? T.gold_hi : T.muted);
    }
    {
        char pre[40];
        if (!strncmp(S.mode, "Target", 6)) snprintf(pre, sizeof pre, "%s", S.mode);
        else if (!strcmp(S.mode, "Off") || !S.mode[0]) snprintf(pre, sizeof pre, "MANUAL");
        else snprintf(pre, sizeof pre, "%s", S.mode);
        for (char *p = pre; *p; p++) *p = toupper((unsigned char)*p);
        int pw = text_w(pre, &hc_font_raj14, 1) + 24;
        lv_obj_t *p = rect(120 - pw / 2, 101, pw, 21, T.bg, 10);
        lv_obj_set_style_border_color(p, C(T.gold_hi), 0);
        lv_obj_set_style_border_width(p, 1, 0);
        lv_obj_t *l = center(103, pre, &hc_font_raj14, T.gold_hi);
        lv_obj_set_style_text_letter_space(l, 1, 0);
    }
    panel(38, 126, 164, 52, T.accent, 1);
    lab(46, 129, "MINING ON", &hc_font_raj10, T.gold);
    {
        int a = active_slot();
        char sp[24];
        if (a >= 0) snprintf(sp, sizeof sp, "SPLIT %d%%", S.pshare[a]);
        else snprintf(sp, sizeof sp, "SPLIT -");
        /* inset ~6 px from the card right edge (Albireo padding polish) */
        label(38, 129, 164 - 6 - 8, sp, &hc_font_raj10, T.gold, LV_TEXT_ALIGN_RIGHT);
        char nm[40];
        const char *state = "offline";
        if (a >= 0) {
            char n[24];
            pool_display_name(a, n, sizeof n);
            snprintf(nm, sizeof nm, "P%d  %s", a + 1, n);
            state = S.pstate[a];
        } else snprintf(nm, sizeof nm, "No pool");
        const char *word = state_word(state);
        uint32_t col = state_col(state);
        /* fit the pool name into the space left of the status dot (manual
           truncation: LV_LABEL_LONG_DOT collapses with these custom fonts) */
        {
            int avail = (194 - text_w(word, &hc_font_raj12, 0) - 10 - 6) - 46;
            size_t L = strlen(nm);
            if (text_w(nm, &hc_font_raj16, 0) > avail) {
                while (L > 3 && text_w(nm, &hc_font_raj16, 0) + text_w("..", &hc_font_raj16, 0) > avail) nm[--L] = 0;
                while (L > 0 && nm[L - 1] == ' ') nm[--L] = 0;
                strcat(nm, "..");
            }
        }
        lab(46, 140, nm, &hc_font_raj16, T.text);
        int ww = text_w(word, &hc_font_raj12, 0);
        dot(194 - ww - 10, 147, 6, col);
        lab(194 - ww, 142, word, &hc_font_raj12, col);
        /* mini split bar */
        int bx = 46, bw = 148, by = 162;
        rect(bx, by, bw, 7, T.track, 3);
        int total = 0;
        for (int i = 0; i < 4; i++) total += S.pshare[i];
        int cx = bx;
        if (total > 0)
            for (int i = 0; i < 4; i++) {
                int w = bw * S.pshare[i] / total;
                if (i == 3) w = bx + bw - cx;
                if (w > 0) rect(cx, by, w, 7, SPLIT[i], 0);
                cx += w;
            }
    }
    {
        char f[48];
        snprintf(f, sizeof f, "%s TH/s \xC2\xB7 %s W", S.ths, S.pw);
        center(185, f, &hc_font_raj13, T.muted);
    }
    draw_dots(207, idx);
}

static void page_pools(int idx) {
    header("POOLS");
    lv_obj_t *bar = rect(50, 54, 140, 16, T.bg, 8);
    lv_obj_set_style_border_color(bar, C(T.accent), 0);
    lv_obj_set_style_border_width(bar, 1, 0);
    {
        char t[40];
        snprintf(t, sizeof t, "%s percentage split", S.profile[0] ? S.profile : "BASE");
        label(50, 54, 140, t, &hc_font_raj11, T.gold, LV_TEXT_ALIGN_CENTER);
    }
    for (int i = 0; i < 4; i++) {
        int y = 74 + i * 23;
        lv_obj_t *r = rect(38, y, 164, 21, T.surface, 5);
        lv_obj_set_style_border_color(r, C(active_slot() == i ? T.accent : T.line), 0);
        lv_obj_set_style_border_width(r, 1, 0);
        char p[4];
        snprintf(p, sizeof p, "P%d", i + 1);
        lab(44, y + 2, p, &hc_font_raj13, SPLIT[i]);
        char pc[8];
        snprintf(pc, sizeof pc, "%d%%", S.pconf[i] ? S.pshare[i] : 0);
        lab(64, y + 3, pc, &hc_font_raj11, T.gold); /* gap after P<n> */
        char nm[32];
        if (!S.pconf[i]) snprintf(nm, sizeof nm, "-");
        else {
            pool_display_name(i, nm, sizeof nm);

        }
        const char *word = S.pconf[i] ? state_word(S.pstate[i]) : "Idle";
        int sww = text_w(word, &hc_font_raj11, 0);
        label(90, y + 2, (196 - sww - 12) - 90, nm, &hc_font_raj13, S.pconf[i] ? T.text : T.idle, LV_TEXT_ALIGN_LEFT);
        uint32_t col = S.pconf[i] ? state_col(S.pstate[i]) : T.idle;
        int ww = text_w(word, &hc_font_raj11, 0);
        dot(196 - ww - 9, y + 8, 5, col);
        lab(196 - ww, y + 3, word, &hc_font_raj11, col);
    }
    {
        int a = active_slot();
        char f[64], nm[24];
        if (a >= 0) {
            pool_display_name(a, nm, sizeof nm);
            snprintf(f, sizeof f, "P%d %s \xC2\xB7 %s \xC2\xB7 %s", a + 1, nm, S.coin, state_word(S.pstate[a]));
        } else snprintf(f, sizeof f, "POOL none \xC2\xB7 Offline");
        center(168, f, &hc_font_raj12, T.muted);
        char g[64];
        if (any_pool_degraded() && S.recheck[0])
            snprintf(g, sizeof g, "SHARES %s/%s \xC2\xB7 RECHECK %s", S.acc, S.rej, S.recheck);
        else snprintf(g, sizeof g, "SHARES %s/%s", S.acc, S.rej);
        center(184, g, &hc_font_raj12, T.gold);
    }
    draw_dots(207, idx);
}

static void page_best(int idx) {
    header("BEST SHARES");
    const char *names[3] = {"ALL TIME", "SESSION", "24 HOUR"};
    const char *vals[3] = {S.best_a, S.best_s, S.best_s};
    for (int i = 0; i < 3; i++) {
        int y = 56 + i * 31;
        if (i == 0) panel(44, y, 152, 27, T.accent, 1);
        else {
            lv_obj_t *r = rect(44, y, 152, 27, T.surface, 6);
            lv_obj_set_style_border_color(r, C(T.gold), 0);
            lv_obj_set_style_border_width(r, 1, 0);
        }
        label(50, y + 7, 44, names[i], &hc_font_raj10, T.gold, LV_TEXT_ALIGN_LEFT);
        lab(98, y + 4, vals[i], &hc_font_orb15, i == 0 ? T.gold_hi : T.primary);
    }
    center(152, "BLOCK ODDS", &hc_font_raj12, T.gold);
    {
        if (S.odds[0]) {
            char n[32];
            fmt_comma(atol(S.odds), n, sizeof n);
            char t[48];
            snprintf(t, sizeof t, "1 in %s", n);
            int a = text_w(t, &hc_font_raj16, 0), b = text_w(" / day", &hc_font_raj13, 0);
            int x = 120 - (a + b) / 2;
            lab(x, 167, t, &hc_font_raj16, T.text);
            lab(x + a, 170, " / day", &hc_font_raj13, T.gold);
        } else {
            center(168, "waiting for network data", &hc_font_raj12, T.muted);
        }
        char f[40];
        snprintf(f, sizeof f, "BLOCKS %d \xC2\xB7 PENDING %d", S.blocks, S.pending);
        center(188, f, &hc_font_raj12, T.muted);
    }
    draw_dots(209, idx);
}

static void page_network(int idx) {
    header("NETWORK");
    /* wifi glyph: three arcs + dot */
    arc_at(120, 66, 16, 3, T.accent, 220, 320);
    arc_at(120, 66, 10, 3, T.accent, 220, 320);
    dot(117, 60, 6, T.accent);
    panel(42, 72, 156, 36, T.accent, 1);
    center(74, "IP ADDRESS", &hc_font_raj10, T.gold);
    center(85, S.ip[0] ? S.ip : "...connecting", &hc_font_orb19, T.primary);
    {
        char h[80];
        snprintf(h, sizeof h, "%s%s", S.host[0] ? S.host : "nano3s", strstr(S.host, ".local") ? "" : ".local");
        center(112, h, &hc_font_raj14, T.text);
        char w[80];
        if (S.ssid[0] && S.rssi[0]) snprintf(w, sizeof w, "Wi-Fi %s \xC2\xB7 %s dBm", S.ssid, S.rssi);
        else if (S.ssid[0]) snprintf(w, sizeof w, "Wi-Fi %s", S.ssid);
        else snprintf(w, sizeof w, "Wi-Fi -");
        label(30, 129, 180, w, &hc_font_raj13, T.muted, LV_TEXT_ALIGN_CENTER);
    }
    rect(70, 147, 100, 1, T.line, 0);
    {
        int a = active_slot();
        char f[64], nm[24];
        if (a >= 0) {
            pool_display_name(a, nm, sizeof nm);
            snprintf(f, sizeof f, "POOL P%d %s \xC2\xB7 %s \xC2\xB7 %s", a + 1, nm, S.coin, state_word(S.pstate[a]));
        } else snprintf(f, sizeof f, "POOL none \xC2\xB7 Offline");
        label(24, 153, 192, f, &hc_font_raj12, T.text, LV_TEXT_ALIGN_CENTER);
        char g[48];
        snprintf(g, sizeof g, "%s TH/s \xC2\xB7 SHARES %s/%s", S.ths, S.acc, S.rej);
        center(170, g, &hc_font_raj12, T.muted);
        center(187, "hcukOS v0.1.0-beta.11", &hc_font_raj11, T.muted);
    }
    draw_dots(207, idx);
}

static lv_point_t clock_ticks[60][2];

static void page_clock(int idx) {
    (void)idx;
    for (int i = 0; i < 60; i++) {
        double a = i * M_PI / 30.0;
        int hour = i % 5 == 0;
        int r1 = hour ? 111 : 113, r2 = 117;
        /* ticks as small rotated... use dots approximation via line object */
        lv_point_t *pts = clock_ticks[i];
        pts[0].x = 120 + (int)lround(r1 * sin(a));
        pts[0].y = 120 - (int)lround(r1 * cos(a));
        pts[1].x = 120 + (int)lround(r2 * sin(a));
        pts[1].y = 120 - (int)lround(r2 * cos(a));
        lv_obj_t *ln = lv_line_create(scr);
        lv_line_set_points(ln, pts, 2);
        lv_obj_set_style_line_color(ln, C(hour ? T.accent : T.line), 0);
        lv_obj_set_style_line_width(ln, hour ? 2 : 1, 0);
    }
    header("CLOCK");
    time_t now = time(NULL) + S.toffset;
    struct tm tm;
    gmtime_r(&now, &tm);
    char t[16], ap[4] = "";
    int hh = tm.tm_hour;
    if (!S.clock24) {
        strcpy(ap, hh >= 12 ? "PM" : "AM");
        hh = hh % 12;
        if (hh == 0) hh = 12;
        snprintf(t, sizeof t, "%d:%02d", hh, tm.tm_min);
    } else snprintf(t, sizeof t, "%02d:%02d", hh, tm.tm_min);
    center(72, t, &hc_font_orb50, T.primary);
    if (ap[0]) lab(196, 112, ap, &hc_font_raj12, T.gold);
    char d[32];
    strftime(d, sizeof d, "%a %d %b %Y", &tm);
    center(134, d, &hc_font_raj15, T.text);
    {
        char tz[48], up[32];
        cp(up, sizeof up, S.tz);
        for (char *p = up; *p; p++) *p = toupper((unsigned char)*p);
        snprintf(tz, sizeof tz, "%s \xC2\xB7 %s", up, S.toffset ? "BST" : (strcmp(S.tz, "Europe/London") ? "" : "GMT"));
        int pw = text_w(tz, &hc_font_raj11, 1) + 18;
        lv_obj_t *p = rect(120 - pw / 2, 156, pw, 17, T.surface, 8);
        lv_obj_set_style_border_color(p, C(T.line), 0);
        lv_obj_set_style_border_width(p, 1, 0);
        lv_obj_t *l = center(157, tz, &hc_font_raj11, T.gold);
        lv_obj_set_style_text_letter_space(l, 1, 0);
    }
    {
        char ip[40];
        snprintf(ip, sizeof ip, "IP %s", S.ip[0] ? S.ip : "...connecting");
        center(180, ip, &hc_font_raj13, T.text);
        char f[40];
        snprintf(f, sizeof f, "%s TH/s \xC2\xB7 %s W", S.ths, S.pw);
        center(196, f, &hc_font_raj12, T.muted);
    }
}

static void page_chips(int idx) {
    header("CHIPS");
    char buf[128];
    cp(buf, sizeof buf, S.chip_temps);
    double temps[12];
    int n = 0;
    char *save = NULL;
    for (char *p = strtok_r(buf, ",", &save); p && n < 12; p = strtok_r(NULL, ",", &save)) temps[n++] = atof(p);
    for (int i = 0; i < 12; i++) {
        double a = i * M_PI / 6.0;
        int x = 120 + (int)lround(78 * sin(a));
        int y = 120 - (int)lround(78 * cos(a));
        double t = i < n ? temps[i] : 0;
        uint32_t col = t <= 0 ? T.idle : t < 70 ? T.ok : t < 85 ? T.gold : T.danger;
        dot(x - 13, y - 13, 26, T.surface);
        char s[8];
        if (t > 0) snprintf(s, sizeof s, "%.0f", t);
        else snprintf(s, sizeof s, "-");
        label(x - 13, y - 8, 26, s, &hc_font_raj12, col, LV_TEXT_ALIGN_CENTER);
    }
    center(104, S.ths, &hc_font_orb24, T.primary);
    center(134, "TH/s", &hc_font_raj13, T.gold);
    draw_dots(214, idx);
}

static void page_paused(void) {
    ring(115, 3, T.gold);
    header("POWER");
    center(84, "HASHING", &hc_font_orb23, T.gold_hi);
    center(112, "PAUSED", &hc_font_orb23, T.gold_hi);
    char ip[40];
    snprintf(ip, sizeof ip, "IP %s", S.ip[0] ? S.ip : "...connecting");
    center(150, ip, &hc_font_raj13, T.text);
    center(170, "Scheduled or manual pause", &hc_font_raj12, T.muted);
}

static void alert_block(int best) {
    ring(115, 5, T.accent);
    ring(108, 1, T.gold);
    center(34, "*", &hc_font_orb24, T.gold);
    if (best) {
        center(64, "NEW ALL-TIME", &hc_font_orb19, T.accent);
        center(90, "BEST", &hc_font_orb23, T.gold_hi);
    } else {
        center(64, "POSSIBLE", &hc_font_orb19, T.accent);
        center(90, "BLOCK!", &hc_font_orb23, T.gold_hi);
    }
    char s[40];
    snprintf(s, sizeof s, "SHARE %s", best ? S.best_a : S.best_s);
    center(120, s, &hc_font_raj16, T.text);
    char p[64];
    snprintf(p, sizeof p, "%s", S.pool);
    center(142, p, &hc_font_raj13, T.muted);
    center(164, best ? "new personal record" : "check pool to confirm", &hc_font_raj13, T.gold);
    center(188, "press button to dismiss", &hc_font_raj11, T.muted);
}

static void alert_fault2(const char *reason, const char *detail, const char *hint, const char *hint2, const char *code) {
    lv_obj_t *r = ring(115, 5, T.danger);
    (void)r;
    center(30, "!", &hc_font_orb24, T.danger);
    center(66, "FAULT", &hc_font_orb21, T.danger);
    center(98, reason, &hc_font_raj16, T.text);
    center(120, detail, &hc_font_raj13, T.muted);
    rect(70, 140, 100, 1, T.line, 0);
    center(hint2 ? 146 : 148, hint, &hc_font_raj13, T.gold_hi);
    if (hint2) center(166, hint2, &hc_font_raj13, T.gold_hi);
    char c[40];
    snprintf(c, sizeof c, "%s · press to dismiss", code);
    center(190, c, &hc_font_raj11, T.muted);
}

/* Pick the active fault: minerd's debounced classification ("fault=" in the
 * status file) when present, otherwise local overheat detection. */
static const char *current_fault(void) {
    if (S.fault[0]) return S.fault;
    kv_load(LIVE_FILE);
    if (kvd("temp_max", 0) >= 95.0) return "therm";
    return "";
}

static void draw_fault(const char *f) {
    char d[48];
    kv_load(LIVE_FILE);
    if (!strcmp(f, "fan")) {
        if (S.fan_rpm >= 0) snprintf(d, sizeof d, "FAN %ld RPM · target %s%%", S.fan_rpm, S.fan[0] ? S.fan : "-");
        else snprintf(d, sizeof d, "FAN stopped · target %s%%", S.fan[0] ? S.fan : "-");
        alert_fault2("FAN STOPPED", d, "Check fan cable & blades", "Hashing paused for safety", "F-FAN");
    } else if (!strcmp(f, "pwr")) {
        double v = kvd("voltage_mv", 0);
        snprintf(d, sizeof d, "CORE %d mV · expected 3392-3704", (int)v);
        alert_fault2("POWER FAULT", d, "Check power supply & cable", "Voltage out of range", "F-PWR");
    } else if (!strcmp(f, "asic")) {
        double ipc = kvd("ipc_connected", 1);
        snprintf(d, sizeof d, "%s", ipc == 0 ? "Board comms lost (IPC)" : "No hashrate from ASIC board");
        alert_fault2("ASIC ERROR", d, "Check board & ribbon cable", "Restart miner if it persists", "F-ASIC");
    } else {
        double tmax = kvd("temp_max", 0);
        snprintf(d, sizeof d, "ASIC %.0f°""C · limit 95°""C", tmax);
        alert_fault2("OVERHEAT", d, "Hashing paused to cool", "Check fan & airflow", "F-THERM");
    }
}

/* ---------------------------------------------------------------- main loop */
static uint32_t now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint32_t)(ts.tv_sec * 1000 + ts.tv_nsec / 1000000);
}

static void clear_screen(void) {
    lv_obj_clean(scr);
    lv_obj_set_style_bg_color(scr, C(T.bg), 0);
    lv_obj_set_style_bg_opa(scr, LV_OPA_COVER, 0);
}

static const char *canon_page(const char *p) {
    if (!strcmp(p, "hc-splash") || !strcmp(p, "splash")) return "splash";
    if (!strcmp(p, "hc-stats") || !strcmp(p, "stats")) return "stats";
    if (!strcmp(p, "hc-mode") || !strcmp(p, "mode")) return "mode";
    if (!strcmp(p, "hc-pools") || !strcmp(p, "split")) return "split";
    if (!strcmp(p, "hc-best") || !strcmp(p, "best")) return "best";
    if (!strcmp(p, "hc-network") || !strcmp(p, "network")) return "network";
    if (!strcmp(p, "hc-clock") || !strcmp(p, "clock")) return "clock";
    if (!strcmp(p, "hc-chips") || !strcmp(p, "chips")) return "chips";
    return NULL;
}


/* ---------------------------------------------------------------- flush hook: rotation, dimming, sleep
 * The ST7789 panel is mounted fixed; rotation is applied in software by
 * writing each flushed area rotated into /dev/fb0. The backlight (GPIO25)
 * is on/off only, so brightness < 100 is done by scaling pixel values. */
int hc_eff_brightness = -1; /* >=0 overrides S.brightness (timeout / quiet hours / wake) */
static uint16_t hc_rot_buf[W * H];
static int hc_bl_state = -1;

static void hc_backlight(int on) {
    if (hc_bl_state == on) return;
    FILE *f = fopen("/sys/class/gpio/gpio25/value", "w");
    if (f) { fputc(on ? '1' : '0', f); fclose(f); hc_bl_state = on; }
}

static uint16_t hc_dim(uint16_t c, int b) {
    if (b >= 100) return c;
    uint32_t r = (c >> 11) & 0x1f, g = (c >> 5) & 0x3f, bl = c & 0x1f;
    r = r * (uint32_t)b / 100; g = g * (uint32_t)b / 100; bl = bl * (uint32_t)b / 100;
    return (uint16_t)((r << 11) | (g << 5) | bl);
}

int hc_lcd_flush_hook(const lv_area_t *area, lv_color_t *color_p) {
    int rot = ((S.rotation % 360) + 360) % 360;
    int b = hc_eff_brightness >= 0 ? hc_eff_brightness : S.brightness;
    if (b < 0) b = 0;
    if (b > 100) b = 100;
    hc_backlight(b > 0);
    if (rot == 0 && b >= 100) return 0;
    int fd = open("/dev/fb0", O_WRONLY);
    if (fd < 0) return 1;
    int x1 = area->x1 < 0 ? 0 : area->x1, y1 = area->y1 < 0 ? 0 : area->y1;
    int x2 = area->x2 >= W ? W - 1 : area->x2, y2 = area->y2 >= H ? H - 1 : area->y2;
    int aw = area->x2 - area->x1 + 1;
    for (int y = y1; y <= y2; y++) {
        for (int x = x1; x <= x2; x++) {
            uint16_t c = ((const uint16_t *)color_p)[(y - area->y1) * aw + (x - area->x1)];
            c = b > 0 ? hc_dim(c, b) : 0;
            int px, py;
            switch (rot) {
            case 90:  px = H - 1 - y; py = x; break;
            case 180: px = W - 1 - x; py = H - 1 - y; break;
            case 270: px = y; py = W - 1 - x; break;
            default:  px = x; py = y; break;
            }
            hc_rot_buf[py * W + px] = c;
        }
    }
    if (rot == 0 || rot == 180) {
        /* rows stay rows: write each output row segment */
        for (int y = y1; y <= y2; y++) {
            int oy = rot == 180 ? H - 1 - y : y;
            int ox0 = rot == 180 ? W - 1 - x2 : x1;
            int n = x2 - x1 + 1;
            if (lseek(fd, (off_t)(oy * W + ox0) * 2, SEEK_SET) < 0) break;
            const uint8_t *src = (const uint8_t *)&hc_rot_buf[oy * W + ox0];
            size_t left = (size_t)n * 2, done = 0;
            while (done < left) { ssize_t k = write(fd, src + done, left - done); if (k <= 0) break; done += (size_t)k; }
        }
    } else {
        /* 90/270: source rows become output columns; write pixel by pixel column runs */
        for (int y = y1; y <= y2; y++) {
            for (int x = x1; x <= x2; x++) {
                int px = rot == 90 ? H - 1 - y : y;
                int py = rot == 90 ? x : W - 1 - x;
                if (lseek(fd, (off_t)(py * W + px) * 2, SEEK_SET) < 0) break;
                if (write(fd, &hc_rot_buf[py * W + px], 2) < 0) break;
            }
        }
    }
    close(fd);
    return 1;
}

void hc_lcd_run(void (*wifi_setup_frame)(uint32_t)) {
    scr = lv_scr_act();
    uint32_t boot = now_ms();
    uint32_t last_tick = boot;
    int cur = -1;              /* index in pages */
    uint32_t page_since = boot;
    char last_btn[64] = "";
    /* beta.2: detect a repeated identical page request (e.g. a 2nd "hc-next")
     * by the page file's modification time, so every press is honoured. */
    struct timespec last_btn_mt = {0, 0};
    int last_btn_mt_valid = 0;
    int splash_done = 0;
    char alert_dismissed[16] = "";
    uint32_t alert_since = 0;
    char last_alert[16] = "";
    char shown[24] = "";
    uint32_t last_draw = 0;
    int fault_ack = 0;
    int fault_showing = 0;
    char fault_kind[12] = "";
    /* sleep / wake */
    uint32_t last_activity = boot;
    long wake_seen = -1;
    struct stat wst;
    uint32_t wake_until_ms = 0;
    int was_dark = 0;

    for (;;) {
        uint32_t now = now_ms();
        lv_tick_inc(now - last_tick);
        last_tick = now;
        load_state();
        build_pages();

        char pg[64] = "";
        read_small(PAGE_FILE, pg, sizeof pg);
        int btn_rewritten = 0;
        {
            struct stat pst;
            if (stat(PAGE_FILE, &pst) == 0) {
                if (last_btn_mt_valid && pg[0] &&
                    (pst.st_mtim.tv_sec != last_btn_mt.tv_sec || pst.st_mtim.tv_nsec != last_btn_mt.tv_nsec))
                    btn_rewritten = 1;
                last_btn_mt = pst.st_mtim;
                last_btn_mt_valid = 1;
            }
        }
        if ((strcmp(pg, last_btn) != 0 || btn_rewritten) && last_btn[0]) last_activity = now;
        /* dark-screen wake request from fb_button (press while LCD dark) */
        {
            char wc[24] = "";
            read_small(WAKE_FILE, wc, sizeof wc);
            long wv = wc[0] ? atol(wc) : -1;
            if (wv != wake_seen) {
                /* ignore a stale wake file left from before this start */
                if (wake_seen != -1 && wv >= 0) wake_until_ms = now + 30000;
                else if (wake_seen == -1 && wv >= 0 && stat(WAKE_FILE, &wst) == 0 && time(NULL) - wst.st_mtime <= 2) wake_until_ms = now + 30000;
                wake_seen = wv;
            }
        }
        if (pg[0] && (strcmp(pg, last_btn) != 0 || btn_rewritten)) {
            /* button / web changed (or rewrote) the page file */
            const char *c = canon_page(pg);
            if (!strcmp(pg, "hc-next")) {
                const char *flt = current_fault();
                if (flt[0] && splash_done && !fault_ack) {
                    /* beta.2: a short press first dismisses a fault screen */
                    fault_ack = 1;
                } else if (S.alert[0] && strcmp(S.alert, alert_dismissed)) {
                    /* a short press first dismisses a best-share / block alert and notifies web GUI */
                    fault_ack = 1;
                    cp(alert_dismissed, sizeof alert_dismissed, S.alert);
                    FILE *adf = fopen("/tmp/hc_alert_dismiss", "w");
                    if (adf) { fputs("1\n", adf); fclose(adf); }
                } else {
                    cur = (cur + 1 + npages) % npages;
                }
            } else if (c) {
                int i = page_index(c);
                if (!strcmp(c, "mode")) {
                    /* long press: dismiss alerts, apply level, show Mode (spec 1.3a) */
                    if (S.alert[0]) {
                        cp(alert_dismissed, sizeof alert_dismissed, S.alert);
                        FILE *adf = fopen("/tmp/hc_alert_dismiss", "w");
                        if (adf) { fputs("1\n", adf); fclose(adf); }
                    }
                    fault_ack = 1;
                }
                if (i >= 0) cur = i;
                else if (!strcmp(c, "splash")) { splash_done = 0; boot = now; }
                else if (!strcmp(c, "chips")) { /* show chips outside carousel */ cur = -2; }
                if (!splash_done && strcmp(c, "splash")) splash_done = 1;
            }
            if (!strcmp(pg, "hc-dismiss")) {
                cp(alert_dismissed, sizeof alert_dismissed, last_alert);
            }
            page_since = now;
            cp(last_btn, sizeof last_btn, pg);
            if (!strcmp(pg, "wifi-setup")) { /* handled below */ }
        }
        if (!splash_done && (now - boot) / 1000 >= (uint32_t)S.splash_secs) {
            splash_done = 1;
            cur = page_index("stats") >= 0 ? page_index("stats") : 0;
            page_since = now;
        }
        if (cur == -1 && splash_done) cur = page_index("stats") >= 0 ? page_index("stats") : 0;
        if (cur >= npages) cur = 0;
        if (splash_done && cur >= 0 && S.carousel && (now - page_since) / 1000 >= (uint32_t)S.dwell) {
            cur = (cur + 1) % npages;
            page_since = now;
        }

        /* ---- sleep: screen timeout, quiet hours, wake ---- */
        int dark = 0, clock_only = 0, dim10 = 0;
        int awake_override = (wake_until_ms && (int32_t)(wake_until_ms - now) > 0);
        {
            const char *al = S.alert;
            int alert_on = al[0] && strcmp(al, alert_dismissed);
            if (alert_on && !strcmp(al, "block") && S.wake_block) awake_override = 1;
            if (alert_on && !strcmp(al, "best") && S.wake_best) awake_override = 1;
            if (S.fault[0] && !fault_ack) awake_override = 1;
        }
        if (S.timeout_min > 0 && (now - last_activity) / 1000 >= (uint32_t)S.timeout_min * 60) dark = 1;
        if (S.quiet) {
            if (!strcmp(S.quiet_mode, "dim")) dim10 = 1;
            else if (!strcmp(S.quiet_mode, "clock")) { dim10 = 1; clock_only = 1; }
            else dark = 1;
        }
        if (S.brightness <= 0) dark = 1;
        if (dark && awake_override) dark = 0;
        if (dark && !was_dark) { /* publish dark state for fb_button */ }
        was_dark = dark;
        {
            FILE *df = fopen(DARK_FILE, "w");
            if (df) { fputs(dark ? "1\n" : "0\n", df); fclose(df); }
        }
        hc_eff_brightness = dark ? 0 : (dim10 && !awake_override ? (S.brightness < 10 ? S.brightness : 10) : S.brightness);

        /* decide what to show */
        char want[24];
        int idx = cur;
        if (!strcmp(pg, "wifi-setup")) cp(want, sizeof want, "wifi");
        else if (!splash_done) cp(want, sizeof want, "splash");
        else if (S.alert[0] && strcmp(S.alert, alert_dismissed)) {
            if (strcmp(S.alert, last_alert)) { cp(last_alert, sizeof last_alert, S.alert); alert_since = now; }
            /* beta.5: mujina-minerd owns the alert duration (default = stay until dismissed;
             * optional 15s / 60s / 300s timer), keeping LCD and Web GUI 100% in sync. */
            cp(want, sizeof want, !strcmp(S.alert, "block") ? "alert-block" : "alert-best");
        } else if (S.paused) cp(want, sizeof want, "paused");
        else if (cur == -2) cp(want, sizeof want, "chips");
        else cp(want, sizeof want, pages[idx < 0 ? 0 : idx]);
        if (!S.alert[0]) { alert_dismissed[0] = 0; last_alert[0] = 0; }

        if (clock_only && !dark && splash_done && strncmp(want, "alert", 5) && strncmp(want, "wifi", 4)) {
            cp(want, sizeof want, "clock");
        }

        if (!strcmp(want, "wifi")) {
            if (wifi_setup_frame) wifi_setup_frame(now);
            cp(shown, sizeof shown, want);
            usleep(50 * 1000);
            continue;
        }

        if (strcmp(want, shown) != 0 || now - last_draw >= 1000) {
            cp(shown, sizeof shown, want);
            last_draw = now;
            clear_screen();
            int di = idx < 0 ? 0 : idx;
            if (!strcmp(want, "splash")) page_splash();
            else if (!strcmp(want, "stats")) page_stats(di);
            else if (!strcmp(want, "mode")) page_mode(di);
            else if (!strcmp(want, "split")) page_pools(di);
            else if (!strcmp(want, "best")) page_best(di);
            else if (!strcmp(want, "network")) page_network(di);
            else if (!strcmp(want, "clock")) page_clock(di);
            else if (!strcmp(want, "chips")) page_chips(di);
            else if (!strcmp(want, "paused")) page_paused();
            else if (!strcmp(want, "alert-block")) alert_block(0);
            else if (!strcmp(want, "alert-best")) alert_block(1);
            else page_stats(di);
            /* fault overlay: overheat / fan / power / ASIC */
            {
                const char *f = current_fault();
                if (!f[0]) { fault_ack = 0; fault_kind[0] = 0; }
                else if (strcmp(f, fault_kind)) { cp(fault_kind, sizeof fault_kind, f); fault_ack = 0; }
                if (f[0] && splash_done && !fault_ack) {
                    clear_screen();
                    draw_fault(f);
                    fault_showing = 1;
                } else fault_showing = 0;
            }
        }
        lv_timer_handler();
        usleep(40 * 1000);
    }
}
