package io.deostone.modern.hud;

import io.deostone.modern.config.ProfileConfig;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.gui.GuiGraphicsExtractor;

/**
 * Vulkan-safe custom crosshair rendered exclusively via GuiGraphicsExtractor.fill().
 */
public final class CrosshairRenderer {
    private CrosshairRenderer() {}

    public static void render(GuiGraphicsExtractor g, ModuleRegistry registry) {
        DeostoneModule mod = registry.get(ModuleRegistry.CUSTOM_CROSSHAIR);
        if (mod == null) {
            return;
        }
        renderAt(g, mod.state(), g.guiWidth() / 2, g.guiHeight() / 2);
    }

    public static void renderAt(GuiGraphicsExtractor g, ProfileConfig.ModuleState state, int cx, int cy) {
        int t = Math.max(1, Math.min(2, state.crosshairThickness));
        int gap = Math.max(1, Math.min(6, state.crosshairGap));
        int armLen = 4;
        int color = resolveColor(state.crosshairColor);
        String shape = state.crosshairShape == null ? "Cross" : state.crosshairShape;

        boolean drawDot = "Dot".equalsIgnoreCase(shape) || "Cross+Dot".equalsIgnoreCase(shape);
        boolean drawCross = !"Dot".equalsIgnoreCase(shape);

        int offsetNeg = t == 2 ? 1 : 0;
        int offsetPos = 1;

        if (drawDot) {
            g.fill(cx - offsetNeg, cy - offsetNeg, cx + offsetPos, cy + offsetPos, color);
        }

        if (drawCross) {
            // Left & Right horizontal arms
            g.fill(cx - offsetNeg - gap - armLen, cy - offsetNeg, cx - offsetNeg - gap, cy + offsetPos, color);
            g.fill(cx + offsetPos + gap, cy - offsetNeg, cx + offsetPos + gap + armLen, cy + offsetPos, color);
            // Top & Bottom vertical arms
            g.fill(cx - offsetNeg, cy - offsetNeg - gap - armLen, cx + offsetPos, cy - offsetNeg - gap, color);
            g.fill(cx - offsetNeg, cy + offsetPos + gap, cx + offsetPos, cy + offsetPos + gap + armLen, color);
        }
    }

    public static int resolveColor(String preset) {
        if (preset == null) {
            return 0xFFFFFFFF;
        }
        return switch (preset) {
            case "Red" -> 0xFFE53935;
            case "Cyan" -> 0xFF26C6DA;
            case "Green" -> 0xFF43A047;
            default -> 0xFFFFFFFF;
        };
    }
}
