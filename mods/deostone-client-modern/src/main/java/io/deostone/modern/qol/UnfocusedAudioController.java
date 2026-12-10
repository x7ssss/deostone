package io.deostone.modern.qol;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.sounds.SoundSource;

/**
 * Scales runtime SoundManager category gains when the game window loses focus,
 * without mutating Options or options.txt, and restores full volume immediately on focus regain.
 */
public final class UnfocusedAudioController {
    private static float appliedGain = 1.0f;

    private UnfocusedAudioController() {}

    public static void onWindowFocusChanged(Minecraft mc, boolean active) {
        if (mc == null || mc.getSoundManager() == null) {
            return;
        }
        sync(mc, DeostoneModernClient.registry(), active);
    }

    public static void sync(Minecraft mc, ModuleRegistry registry, boolean active) {
        if (mc == null || mc.getSoundManager() == null) {
            return;
        }
        float desired = 1.0f;
        if (!active && registry != null && registry.isEnabled(ModuleRegistry.UNFOCUSED_LIMITER)) {
            DeostoneModule mod = registry.get(ModuleRegistry.UNFOCUSED_LIMITER);
            if (mod != null) {
                if (mod.state().muteWhenUnfocused) {
                    desired = 0.0f;
                } else {
                    int pct = Math.max(0, Math.min(100, mod.state().unfocusedVolume));
                    desired = pct / 100.0f;
                }
            }
        }
        if (Math.abs(desired - appliedGain) > 0.001f) {
            for (SoundSource source : SoundSource.values()) {
                mc.getSoundManager().updateCategoryVolume(source, desired);
            }
            appliedGain = desired;
        }
    }
}
