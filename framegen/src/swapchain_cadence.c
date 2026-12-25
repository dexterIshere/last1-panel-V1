/* The cadence of the application's presents, the governor that reads it, and the spare image
 * the next companion goes into. */

#include "swapchain_internal.h"

/* Returns this present's ordinal, which the work thread's governor paces on. */
uint64_t afmf_sc_update_cadence(struct afmf_device *dev, struct afmf_swapchain *sc)
{
    struct timespec now;
    bool have_now = clock_gettime(CLOCK_MONOTONIC, &now) == 0;

    pthread_mutex_lock(&dev->lock);
    /* Cadence is measured between consecutive present calls on the CPU side: enough to size the
     * pacing work, not a measurement of when the frame reached the display. */
    if (have_now) {
        if (sc->present_count > 0) {
            double dt = elapsed_ms(&sc->last_present, &now);
            sc->frame_time_ms_accum += dt;
            sc->frame_time_samples++;
            /* Smoothed for pacing and the governor: quick enough to follow a scene change,
             * steady enough not to jitter the hold with every frame. Ignores loading pauses,
             * and a single hitch moves it by at most a factor of two: a 100 ms frame in a
             * 6 ms cadence must not turn the next holds into 20 ms ones and trip the fps floor. */
            pthread_mutex_lock(&sc->job_lock); /* the work thread reads them for the governor and the pacing */
            if (dt < 250.0) {
                if (sc->frame_ms_ema > 0.0 && dt > 2.0 * sc->frame_ms_ema)
                    dt = 2.0 * sc->frame_ms_ema;
                sc->frame_ms_ema = sc->frame_ms_ema == 0.0 ? dt : 0.9 * sc->frame_ms_ema + 0.1 * dt;
                double blocked = sc->blocked_ms < dt ? sc->blocked_ms : dt;
                sc->blocked_ms_ema = 0.9 * sc->blocked_ms_ema + 0.1 * blocked;
            }
            sc->blocked_ms = 0.0;
            pthread_mutex_unlock(&sc->job_lock);
        }
        sc->last_present = now;
    }
    sc->present_count++;
    if (sc->frame_time_samples == AFMF_STATS_INTERVAL) {
        double n = (double)sc->frame_time_samples;
        double frame_ms = sc->frame_time_ms_accum / n;
        /* Where the application's thread waits (the hook: with AFMF_PROFILE this is the number
         * that says whether the layer costs the game host time), then the layer's two threads. */
#define STATS_LINE                                                                                \
    "swapchain %p: %" PRIu64 " presents, %" PRIu64 " generated, %" PRIu64 " no free image; "    \
    "%.2f ms between presents (%.0f real fps); in the hook %.0f us per present; work thread: "  \
    "slot fence %.0f, acquire %.0f, record %.0f, submit %.0f; presentation thread: present "     \
    "generated %.0f, present real %.0f, refill %.0f, gpu done +%.2f ms, pacing hold %.2f ms; "  \
    "governor step %u"
#define STATS_ARGS                                                                                \
    (void *)sc->handle, sc->present_count, sc->generated, sc->skipped_no_image, frame_ms,       \
        1e3 / frame_ms, 1e3 * sc->hook_ms / n, 1e3 * sc->fence_ms / n, 1e3 * sc->acquire_ms / n, \
        1e3 * sc->record_ms / n, 1e3 * sc->submit_ms / n, 1e3 * sc->present_ms / n,             \
        1e3 * sc->present_real_ms / n, 1e3 * sc->refill_ms / n, sc->gpu_delay_ms / n,           \
        sc->hold_ms / n, sc->governor_step
        pthread_mutex_lock(&sc->job_lock); /* the threads' counters */
        if (afmf_config_get()->profile)
            AFMF_INFO(STATS_LINE, STATS_ARGS);
        else
            AFMF_DEBUG(STATS_LINE, STATS_ARGS);
#undef STATS_LINE
#undef STATS_ARGS
        sc->present_ms = sc->present_real_ms = sc->refill_ms = sc->gpu_delay_ms = sc->hold_ms = 0.0;
        sc->fence_ms = sc->acquire_ms = sc->record_ms = sc->submit_ms = 0.0;
        pthread_mutex_unlock(&sc->job_lock);
        sc->frame_time_ms_accum = 0.0;
        sc->frame_time_samples = 0;
        sc->hook_ms = 0.0;
    }
    uint64_t ordinal = sc->present_count;
    pthread_mutex_unlock(&dev->lock);
    return ordinal;
}

/* Images per real frame the screen has room for, when its refresh rate is known: one more only
 * once they all fit in a real frame's time, and one less when they no longer do. More than the
 * screen shows is work for nothing, and with vertical sync it slows the game down. The
 * frame time counted is the one the game would have without waiting on the screen: held back
 * by vertical sync at three images, it must still come back to two when it could render faster
 * than a third of the refresh rate. A change needs a second's worth of frames asking for it.
 *
 * Last1 Panel: down to one, the game's own. Vertical sync shows every image and holds the game
 * at half the refresh rate: two are still worth it when they don't fit, until the game nearly
 * fills the screen by itself (four fifths of it, and two again under two thirds). */
static uint32_t images_per_frame(struct afmf_swapchain *sc, bool vsync)
{
    const struct afmf_config *cfg = afmf_config_get();
    uint32_t most = sc->companions + 1u;
    if (cfg->refresh_hz == 0)
        return sc->shown = most;
    if (sc->shown == 0u)
        sc->shown = 2u;
    if (sc->frame_ms_ema <= 0.0)
        return sc->shown;
    double free_ms = sc->frame_ms_ema - sc->blocked_ms_ema;
    if (free_ms < 0.5 * sc->frame_ms_ema)
        free_ms = 0.5 * sc->frame_ms_ema;
    double refreshes = (double)cfg->refresh_hz * free_ms / 1e3; /* per real frame */
    uint32_t wanted = sc->shown;
    while (wanted < most && refreshes >= (vsync && wanted == 1u ? 1.5 : 0.97 * (double)(wanted + 1u)))
        wanted++;
    while (wanted > 1u && refreshes < (vsync && wanted == 2u ? 1.25 : 0.85 * (double)wanted))
        wanted--;
    if (wanted == sc->shown) {
        sc->shown_votes = 0;
        return sc->shown;
    }
    if (wanted != sc->shown_wanted) {
        sc->shown_wanted = wanted;
        sc->shown_votes = 0;
    }
    if (++sc->shown_votes >= AFMF_MULTIPLIER_FRAMES) {
        AFMF_INFO("swapchain %p: x%u -> x%u (the screen shows %u images a second, the game makes %.0f)",
                  (void *)sc->handle, sc->shown, wanted, cfg->refresh_hz, 1e3 / free_ms);
        sc->shown = wanted;
        sc->shown_votes = 0;
    }
    return sc->shown;
}

/* Whether this present gets a companion, after the governor has looked at how late the last
 * generated frame was ready and at the real frame rate. */
static bool governor_allows(struct afmf_swapchain *sc, double last_delay_ms, uint64_t ordinal, bool vsync)
{
    const struct afmf_config *cfg = afmf_config_get();
    double frame_ms = sc->frame_ms_ema;
    uint32_t images = images_per_frame(sc, vsync);
    if (cfg->min_fps > 0 && frame_ms > 0.0) {
        /* Two thresholds, or a game sitting on the floor turns generation on and off with every
         * frame: doubling lightens the GPU, the rate rises, the floor clears, the companions
         * come back and it drops again. Generation returns once the rate is a tenth above the
         * floor, and the governor's streaks restart: what they counted is from before it.
         *
         * Last1 Panel: a game that drops right after the companions came back drops because of
         * them (vertical sync on a screen slower than we were told, a GPU with nothing to spare).
         * They stay away longer each time, instead of coming and going the whole game. */
        double floor_ms = 1e3 / cfg->min_fps;
        if (!sc->under_floor && frame_ms > floor_ms) {
            sc->under_floor = true;
            if (ordinal - sc->floor_change > AFMF_FLOOR_FRAMES)
                sc->floor_rest = 0;
            else
                sc->floor_rest = sc->floor_rest == 0 ? AFMF_FLOOR_FRAMES : 4u * sc->floor_rest;
            sc->floor_change = ordinal;
        } else if (sc->under_floor && frame_ms < 0.9 * floor_ms &&
                   ordinal - sc->floor_change >= sc->floor_rest) {
            sc->under_floor = false;
            sc->floor_change = ordinal;
            sc->late_streak = sc->early_streak = 0;
        }
        if (sc->under_floor)
            return false;
    }
    if (images < 2u)
        return false; /* the game fills the screen by itself */
    if (!cfg->governor || frame_ms <= 0.0)
        return true;

    double ratio = last_delay_ms / frame_ms;
    uint32_t before = sc->governor_step;
    if (ratio > AFMF_GOVERNOR_LATE) {
        sc->early_streak = 0;
        if (++sc->late_streak >= AFMF_GOVERNOR_LATE_FRAMES && sc->governor_step < AFMF_GOVERNOR_STEPS) {
            sc->governor_step++;
            sc->late_streak = 0;
        }
    } else if (ratio < AFMF_GOVERNOR_EARLY) {
        sc->late_streak = 0;
        if (++sc->early_streak >= AFMF_GOVERNOR_EARLY_FRAMES && sc->governor_step > 0) {
            sc->governor_step--;
            sc->early_streak = 0;
        }
    }
    if (sc->governor_step != before) {
        if (sc->fg != NULL)
            afmf_framegen_set_levels(sc->fg, sc->governor_step >= 1 ? 5u
                                                                    : afmf_framegen_max_levels(sc->fg));
        AFMF_INFO("swapchain %p: governor step %u (generated frame ready %.0f%% into the frame): %s",
                  (void *)sc->handle, sc->governor_step, 100.0 * ratio,
                  sc->governor_step == 0   ? "every frame, full search"
                  : sc->governor_step == 1 ? "every frame, five search levels, one companion"
                  : sc->governor_step == 2 ? "one companion in two"
                                           : "one companion in three");
    }
    /* Step 2 and 3 thin the companions out; the reduced frames still enter the history. The
     * frame's own ordinal decides, not the present counter, which the application's thread has
     * moved on by the frames still queued. */
    uint64_t every = sc->governor_step >= 2 ? sc->governor_step : 1;
    return ordinal % every == 0;
}

/* Generated frames this present gets: what the screen has room for, or one from the
 * governor's first step on (two or three interpolations and their presents are what an
 * overloaded GPU can shed first), or none. `vsync`: every image waits its turn on the screen.
 * Called with job_lock held. */
uint32_t afmf_sc_companions_for(struct afmf_swapchain *sc, double last_delay_ms, uint64_t ordinal,
                                bool vsync)
{
    if (!governor_allows(sc, last_delay_ms, ordinal, vsync)) {
        sc->reduced_frames++;
        return 0;
    }
    return sc->governor_step >= 1 ? 1u : sc->shown - 1u;
}

/* Acquires the spares that are missing, waiting at most `timeout` for the first of them (0 from
 * the presentation thread: it must not hold the swapchain lock) and not at all for the others.
 * Stops at the first the presentation engine has none for. Caller holds the lock. */
void afmf_sc_spare_refill(struct afmf_device *dev, struct afmf_swapchain *sc, uint64_t timeout)
{
    for (uint32_t k = 0; k < sc->companions; k++) {
        if (sc->spare_valid[k])
            continue;
        VkResult res = dev->fns.acquire_next_image(dev->handle, sc->handle, timeout, VK_NULL_HANDLE,
                                                   sc->spare_fence[k], &sc->spare_image[k]);
        sc->spare_valid[k] = res == VK_SUCCESS || res == VK_SUBOPTIMAL_KHR;
        if (!sc->spare_valid[k])
            break;
        timeout = 0;
    }
}

/* Hands out up to `want` spares for this frame's companions, those the presentation engine has
 * released; returns how many (0 leaves them for the next frame, or means there was none to be
 * had). Only the acquires and the spares' state need the swapchain lock: the fence waits run
 * without it, so the presentation thread keeps presenting meanwhile. The thread only refills a
 * spare once its `spare_valid` drops, so its fence is reset before that, and never raced. */
uint32_t afmf_sc_spare_take(struct afmf_device *dev, struct afmf_swapchain *sc, uint32_t *images,
                            uint32_t want)
{
    /* AFMF_ACQUIRE_TIMEOUT_US bounds the whole wait for released images: the acquires, in
     * slices so the presentation thread keeps its turn (its presents are what free images),
     * then the release fences. */
    uint64_t left = afmf_config_get()->acquire_timeout_ns;
    bool valid[AFMF_MAX_COMPANIONS];
    uint32_t spare[AFMF_MAX_COMPANIONS];
    if (want > sc->companions)
        want = sc->companions;
    for (;;) {
        uint64_t slice = left > AFMF_ACQUIRE_SLICE_NS ? AFMF_ACQUIRE_SLICE_NS : left;
        uint32_t have = 0;
        wsi_take(sc);
        afmf_sc_spare_refill(dev, sc, slice);
        for (uint32_t k = 0; k < sc->companions; k++) {
            valid[k] = sc->spare_valid[k];
            spare[k] = sc->spare_image[k];
            have += valid[k] ? 1u : 0u;
        }
        wsi_give(sc);
        left -= slice;
        if (have >= want || left == 0)
            break;
    }
    /* The release fence gets at least a slice even when the acquire spent the whole budget:
     * the image is there, and a companion is worth a millisecond of the work thread. */
    uint64_t fence_wait = left > AFMF_ACQUIRE_SLICE_NS ? left : AFMF_ACQUIRE_SLICE_NS;
    uint32_t taken = 0;
    for (uint32_t k = 0; k < sc->companions && taken < want; k++) {
        if (!valid[k])
            continue;
        if (dev->fns.wait_for_fences(dev->handle, 1, &sc->spare_fence[k], VK_TRUE, fence_wait) != VK_SUCCESS)
            continue; /* still with the presentation engine: it stays for a later frame */
        fence_wait = AFMF_ACQUIRE_SLICE_NS;
        (void)dev->fns.reset_fences(dev->handle, 1, &sc->spare_fence[k]);
        wsi_take(sc);
        sc->spare_valid[k] = false;
        wsi_give(sc);
        images[taken++] = spare[k];
    }
    return taken;
}
