package io.deostone.client.modules;

import io.deostone.client.DeostoneClientMod;
import net.minecraft.client.Minecraft;
import net.minecraft.client.options.KeyBinding;

/**
 * Smooth scroll-adjustable Zoom with GCD-safe sensitivity scaling.
 */
public final class ZoomManager {
    private static final float DEFAULT_DIVISOR = 4.0f;
    private static final float MIN_DIVISOR = 2.0f;
    private static final float MAX_DIVISOR = 16.0f;

    private boolean active = false;
    private float targetDivisor = DEFAULT_DIVISOR;
    private float currentDivisor = 1.0f;
    private long lastUpdateNs = 0L;

    public void tick(Minecraft mc, KeyBinding zoomKey) {
        boolean allowed = DeostoneClientMod.profile().zoom
                && mc.screen == null
                && mc.player != null
                && zoomKey != null
                && zoomKey.isPressed();

        if (allowed && !active) {
            active = true;
            targetDivisor = DEFAULT_DIVISOR;
        } else if (!allowed && active) {
            active = false;
            targetDivisor = DEFAULT_DIVISOR;
        }
    }

    public void reset() {
        active = false;
        targetDivisor = DEFAULT_DIVISOR;
        currentDivisor = 1.0f;
    }

    public boolean isZoomActive() {
        return active;
    }

    public void onMouseWheel(int dWheel) {
        if (!active || dWheel == 0) {
            return;
        }
        float step = dWheel > 0 ? 1.22f : (1.0f / 1.22f);
        float next = targetDivisor * step;
        if (next < MIN_DIVISOR) {
            next = MIN_DIVISOR;
        } else if (next > MAX_DIVISOR) {
            next = MAX_DIVISOR;
        }
        targetDivisor = next;
    }

    /**
     * Advances smooth zoom transition once per render frame and returns the effective FOV divisor.
     */
    public float updateAndGetDivisor() {
        long now = System.nanoTime();
        float dtSec = lastUpdateNs == 0L ? 0.016f : Math.min(0.05f, Math.max(0.0001f, (now - lastUpdateNs) / 1_000_000_000.0f));
        lastUpdateNs = now;

        float goal = active ? targetDivisor : 1.0f;
        float alpha = 1.0f - (float) Math.exp(-18.0d * dtSec);
        currentDivisor += (goal - currentDivisor) * alpha;
        if (Math.abs(goal - currentDivisor) < 0.002f) {
            currentDivisor = goal;
        }
        return Math.max(1.0f, currentDivisor);
    }

    /**
     * Scales sensitivity cleanly through vanilla's cubic mouseSensitivity curve so integer
     * mouse deltas stay quantized through {@code updateLocalPlayerCamera}.
     */
    public float scaleSensitivity(float vanillaSensitivity) {
        if (!active && currentDivisor <= 1.01f) {
            return vanillaSensitivity;
        }
        float divisor = active ? targetDivisor : currentDivisor;
        float vanillaF = vanillaSensitivity * 0.6f + 0.2f;
        float scaledF = vanillaF / (float) Math.cbrt(divisor);
        if (scaledF < 0.05f) {
            scaledF = 0.05f;
        }
        return (scaledF - 0.2f) / 0.6f;
    }
}
