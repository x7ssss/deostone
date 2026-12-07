package io.deostone.client.hud;

import net.minecraft.client.Minecraft;
import net.minecraft.client.render.Window;

/**
 * Shared responsive scaling helper for HUD widgets in compact windowed mode.
 */
public final class HudScale {
    private HudScale() {
    }

    public static float widgetScale(Minecraft mc, Window window) {
        if (mc == null || window == null) {
            return 1.0f;
        }
        double scaledW = window.getScaledWidth();
        if (mc.width < 1100 || scaledW < 500.0d) {
            return (mc.width < 900 || scaledW < 420.0d) ? 0.75f : 0.85f;
        }
        return 1.0f;
    }
}
