package io.deostone.client.modules;

import io.deostone.client.DeostoneClientMod;
import net.minecraft.entity.Entity;

/**
 * Provides smooth 1.7-style sneak eye-height camera interpolation without
 * modifying gameplay collision or raycast eye heights.
 */
public final class OldAnimationsManager {
    private float currentEyeHeight = 1.62f;
    private boolean initialized = false;
    private long lastFrameNs = 0L;

    public float smoothedEyeHeight(Entity camera) {
        if (camera == null) {
            return 1.62f;
        }
        float target = camera.getEyeHeight();
        if (!DeostoneClientMod.profile().oldAnimations) {
            currentEyeHeight = target;
            initialized = true;
            lastFrameNs = System.nanoTime();
            return target;
        }

        long now = System.nanoTime();
        if (!initialized) {
            currentEyeHeight = target;
            initialized = true;
            lastFrameNs = now;
            return target;
        }

        float dtSec = Math.min(0.05f, Math.max(0.0001f, (now - lastFrameNs) / 1_000_000_000.0f));
        lastFrameNs = now;

        float alpha = 1.0f - (float) Math.exp(-16.0d * dtSec);
        currentEyeHeight += (target - currentEyeHeight) * alpha;
        if (Math.abs(target - currentEyeHeight) < 0.0005f) {
            currentEyeHeight = target;
        }
        return currentEyeHeight;
    }

    public void reset() {
        initialized = false;
        lastFrameNs = 0L;
    }
}
