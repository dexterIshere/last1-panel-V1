/* Last1 Panel: the real src/swapchain_cadence.c in front of a simulated game and screen (clock
 * included), to see what a player would: the game's own frames, the ones added, and how often
 * generation comes and goes. */

#include "swapchain_internal.h"

#include <math.h>
#include <stdio.h>

static double now_ms;
static struct afmf_config config = {.log_level = AFMF_LOG_ERROR, .multiplier = 3, .governor = true, .min_fps = 40};

/* linked with --wrap=clock_gettime */
int __wrap_clock_gettime(clockid_t clock, struct timespec *t);
int __wrap_clock_gettime(clockid_t clock, struct timespec *t)
{
    (void)clock;
    t->tv_sec = (time_t)(now_ms / 1e3);
    t->tv_nsec = (long)((now_ms - 1e3 * (double)t->tv_sec) * 1e6);
    return 0;
}

const struct afmf_config *afmf_config_get(void)
{
    return &config;
}

void afmf_log(enum afmf_log_level level, const char *format, ...)
{
    (void)level;
    (void)format;
}

void afmf_framegen_set_levels(struct afmf_framegen *fg, uint32_t levels)
{
    (void)fg;
    (void)levels;
}

uint32_t afmf_framegen_max_levels(const struct afmf_framegen *fg)
{
    (void)fg;
    return 7;
}

struct pc {
    double hz;       /* what the screen really shows */
    uint32_t told;   /* what the launcher told the layer (0: unknown) */
    bool vsync;
    bool unseen;     /* the game waits for the screen outside the layer (DXVK's frame latency) */
    double frame_ms; /* what the game needs for a frame, on its own */
    double cost_ms;  /* what an added frame takes from it */
    double heavy_ms; /* the same in a heavy scene, five seconds out of ten */
};

struct seen {
    double real, added; /* a second, over the last 30 s */
    unsigned changes;   /* times generation came or went, over the whole minute */
};

/* A minute of game. With vertical sync every image takes a refresh of its own, and the game
 * waits once 4 of them are queued. */
static struct seen play(struct pc pc)
{
    static struct afmf_device dev;
    static struct afmf_swapchain sc;
    memset(&sc, 0, sizeof sc);
    pthread_mutex_init(&dev.lock, NULL);
    pthread_mutex_init(&sc.job_lock, NULL);
    sc.companions = 2;
    sc.present_mode = pc.vsync ? VK_PRESENT_MODE_FIFO_KHR : VK_PRESENT_MODE_IMMEDIATE_KHR;
    config.refresh_hz = pc.told;

    const double refresh = 1e3 / pc.hz, start = now_ms, end = start + 60e3;
    double queued[4] = {0.0}; /* when the last images leave the queue, oldest first */
    struct seen seen = {0};
    bool adding = true;
    while (now_ms < end) {
        uint64_t ordinal = afmf_sc_update_cadence(&dev, &sc);
        uint32_t added = afmf_sc_companions_for(&sc, 0.3 * pc.frame_ms, ordinal, pc.vsync);
        if (now_ms - start >= 30e3) {
            seen.real += 1.0 / 30.0;
            seen.added += added / 30.0;
        }
        if ((added > 0) != adding) {
            adding = !adding;
            seen.changes++;
        }

        bool heavy = pc.heavy_ms > 0.0 && fmod(now_ms - start, 10e3) >= 5e3;
        double needs = heavy ? pc.heavy_ms : pc.frame_ms;
        double next = now_ms + needs + added * pc.cost_ms;
        if (pc.vsync) {
            for (uint32_t k = 0; k <= added; k++) {
                double from = queued[3] > now_ms ? queued[3] : now_ms;
                memmove(queued, queued + 1, 3 * sizeof queued[0]);
                queued[3] = (floor(from / refresh + 1e-6) + 1.0) * refresh;
            }
            if (queued[0] > next) {
                if (!pc.unseen)
                    sc.blocked_ms += queued[0] - next;
                next = queued[0];
            }
        }
        now_ms = next;
    }
    pthread_mutex_destroy(&sc.job_lock);
    pthread_mutex_destroy(&dev.lock);
    return seen;
}

static int failures;

static void expect(const char *what, struct pc pc, double real, double added, unsigned changes)
{
    struct seen seen = play(pc);
    bool ok = seen.real > 0.97 * real && seen.real < 1.03 * real && fabs(seen.added - added) < 3.0 &&
              seen.changes <= changes;
    printf("%s %s: %.0f frames a second and %.0f added (%.0f and %.0f expected), %u changes (%u at most)\n",
           ok ? "ok    " : "FAILED", what, seen.real, seen.added, real, added, seen.changes, changes);
    failures += !ok;
}

int main(void)
{
    now_ms = 1e3;

    /* room for more: one or two added */
    expect("60 fps, 144 Hz", (struct pc){.hz = 144, .told = 144, .frame_ms = 1e3 / 60}, 60, 60, 0);
    expect("60 fps, 144 Hz, vsync", (struct pc){.hz = 144, .told = 144, .vsync = true, .frame_ms = 1e3 / 60}, 60, 60, 0);
    expect("60 fps, 240 Hz", (struct pc){.hz = 240, .told = 240, .frame_ms = 1e3 / 60}, 60, 120, 0);
    expect("90 fps, 144 Hz, vsync", (struct pc){.hz = 144, .told = 144, .vsync = true, .frame_ms = 1e3 / 90}, 72, 72, 0);
    expect("60 fps, 90 Hz, vsync", (struct pc){.hz = 90, .told = 90, .vsync = true, .frame_ms = 1e3 / 58}, 45, 45, 0);

    /* the game fills the screen by itself: nothing added */
    expect("200 fps, 144 Hz", (struct pc){.hz = 144, .told = 144, .frame_ms = 5}, 200, 0, 1);
    expect("100 fps, 144 Hz", (struct pc){.hz = 144, .told = 144, .frame_ms = 10}, 100, 0, 1);
    expect("200 fps, 144 Hz, vsync", (struct pc){.hz = 144, .told = 144, .vsync = true, .frame_ms = 5}, 144, 0, 1);

    /* added frames that cost the game its own: they give up, instead of coming and going */
    expect("60 Hz screen taken for a 144 Hz one", (struct pc){.hz = 60, .told = 144, .vsync = true, .frame_ms = 14}, 60, 0, 9);
    expect("60 Hz screen, rate unknown", (struct pc){.hz = 60, .vsync = true, .frame_ms = 8}, 60, 0, 9);
    expect("75 Hz screen, rate unknown, game waiting outside the layer",
           (struct pc){.hz = 75, .vsync = true, .unseen = true, .frame_ms = 8}, 75, 0, 9);
    expect("GPU with nothing to spare", (struct pc){.hz = 144, .told = 144, .frame_ms = 22, .cost_ms = 5}, 45.5, 0, 9);

    /* the game's own heavy scenes: they come back after each one */
    expect("heavy scenes", (struct pc){.hz = 144, .told = 144, .frame_ms = 13, .cost_ms = 1, .heavy_ms = 33}, 50, 42, 12);

    return failures != 0;
}
