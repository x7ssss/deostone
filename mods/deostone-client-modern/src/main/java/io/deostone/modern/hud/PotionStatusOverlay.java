package io.deostone.modern.hud;

import io.deostone.modern.config.ProfileConfig;
import io.deostone.modern.ui.Theme;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.client.gui.Hud;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.core.Holder;
import net.minecraft.resources.Identifier;
import net.minecraft.world.effect.MobEffect;
import net.minecraft.world.effect.MobEffectInstance;
import net.minecraft.world.effect.MobEffects;

import java.util.Collection;
import java.util.HashMap;
import java.util.Iterator;
import java.util.Map;

/**
 * Zero-allocation Potion Status HUD overlay supporting Full, Compact, and Duration Bars modes.
 * Tick data is computed in ClientTickEvents.END_CLIENT_TICK to avoid per-frame allocations.
 */
public final class PotionStatusOverlay {
    public static final String[] DISPLAY_MODES = {"Full", "Compact", "Duration Bars"};

    private static final int MAX_EFFECTS = 12;
    private static final int TIMER_WHITE = 0xFFFFFFFF;
    private static final int TIMER_GOLD = 0xFFFFAA00;
    private static final int TIMER_RED_BRIGHT = 0xFFFF5555;
    private static final int TIMER_RED_DIM = 0xFF882222;
    private static final int TIMER_AQUA = 0xFF55FFFF;

    private static final String[] ROMAN = {"", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"};

    private static final class PotionEntry {
        Holder<MobEffect> effect;
        Identifier sprite;
        int effectColor = 0xFFFFFFFF;
        int amplifier = -1;
        int durationTicks = 0;
        int maxDurationTicks = 1;
        int cachedSeconds = Integer.MIN_VALUE;
        boolean infinite = false;
        boolean ambient = false;
        String nameWithAmp = "";
        String timerText = "";

        void updateFromInstance(MobEffectInstance inst, int trackedMaxTicks) {
            Holder<MobEffect> eff = inst.getEffect();
            int amp = inst.getAmplifier();
            if (eff != effect || amp != amplifier) {
                effect = eff;
                amplifier = amp;
                sprite = Hud.getMobEffectSprite(eff);
                effectColor = 0xFF000000 | (eff.value().getColor() & 0x00FFFFFF);
                String baseName = eff.value().getDisplayName().getString();
                if (amp >= 0) {
                    nameWithAmp = baseName + " " + toRoman(amp + 1);
                } else {
                    nameWithAmp = baseName;
                }
            }
            ambient = inst.isAmbient();
            boolean isInf = inst.isInfiniteDuration();
            durationTicks = isInf ? -1 : Math.max(0, inst.getDuration());
            maxDurationTicks = Math.max(1, trackedMaxTicks);
            updateTimerText(isInf, isInf ? -1 : durationTicks / 20);
        }

        void setMock(Holder<MobEffect> eff, String label, int seconds, int maxSeconds, boolean isInf) {
            effect = eff;
            sprite = Hud.getMobEffectSprite(eff);
            effectColor = 0xFF000000 | (eff.value().getColor() & 0x00FFFFFF);
            nameWithAmp = label;
            ambient = false;
            durationTicks = isInf ? -1 : seconds * 20;
            maxDurationTicks = Math.max(1, maxSeconds * 20);
            updateTimerText(isInf, isInf ? -1 : seconds);
        }

        private void updateTimerText(boolean isInf, int secs) {
            if (isInf) {
                if (!infinite || !"∞".equals(timerText)) {
                    infinite = true;
                    cachedSeconds = -1;
                    timerText = "∞";
                }
                return;
            }
            if (infinite || secs != cachedSeconds) {
                infinite = false;
                cachedSeconds = secs;
                int mins = secs / 60;
                int rem = secs % 60;
                timerText = rem < 10 ? (mins + ":0" + rem) : (mins + ":" + rem);
            }
        }
    }

    private final PotionEntry[] liveEntries = new PotionEntry[MAX_EFFECTS];
    private final PotionEntry[] mockEntries = new PotionEntry[3];
    private final Map<Holder<MobEffect>, Integer> maxDurationByEffect = new HashMap<>();
    private final Map<Holder<MobEffect>, Boolean> seenThisTick = new HashMap<>();

    private int liveCount = 0;
    private boolean mockInitialized = false;
    private int lastWidth = 112;
    private int lastHeight = 62;

    public PotionStatusOverlay() {
        for (int i = 0; i < MAX_EFFECTS; i++) {
            liveEntries[i] = new PotionEntry();
        }
        for (int i = 0; i < mockEntries.length; i++) {
            mockEntries[i] = new PotionEntry();
        }
    }

    public void updateTick(Minecraft mc) {
        LocalPlayer player = mc.player;
        if (player == null) {
            liveCount = 0;
            maxDurationByEffect.clear();
            return;
        }
        Collection<MobEffectInstance> active = player.getActiveEffects();
        if (active.isEmpty()) {
            liveCount = 0;
            maxDurationByEffect.clear();
            return;
        }

        seenThisTick.clear();
        int idx = 0;
        for (MobEffectInstance inst : active) {
            if (idx >= MAX_EFFECTS) {
                break;
            }
            Holder<MobEffect> eff = inst.getEffect();
            seenThisTick.put(eff, Boolean.TRUE);
            int dur = inst.isInfiniteDuration() ? 1 : Math.max(1, inst.getDuration());
            Integer prevMax = maxDurationByEffect.get(eff);
            int maxDur = prevMax == null || dur > prevMax ? dur : prevMax;
            maxDurationByEffect.put(eff, maxDur);

            liveEntries[idx].updateFromInstance(inst, maxDur);
            idx++;
        }
        liveCount = idx;

        Iterator<Holder<MobEffect>> it = maxDurationByEffect.keySet().iterator();
        while (it.hasNext()) {
            if (!seenThisTick.containsKey(it.next())) {
                it.remove();
            }
        }
    }

    private void ensureMockData() {
        if (mockInitialized) {
            return;
        }
        mockInitialized = true;
        mockEntries[0].setMock(MobEffects.SPEED, "Speed II", 102, 180, false);
        mockEntries[1].setMock(MobEffects.FIRE_RESISTANCE, "Fire Resistance", 22, 60, false);
        mockEntries[2].setMock(MobEffects.STRENGTH, "Strength I", 7, 60, false);
    }

    public int lastWidth() {
        return lastWidth;
    }

    public int lastHeight() {
        return lastHeight;
    }

    public void render(
            GuiGraphicsExtractor g,
            Font font,
            ProfileConfig.ModuleState state,
            int x,
            int y,
            float alpha,
            boolean editorPreview,
            boolean forceMock
    ) {
        boolean hideAmbient = state != null && state.potionHideAmbient;
        int visibleLive = countVisible(liveEntries, liveCount, hideAmbient);
        boolean useMock = forceMock || (editorPreview && visibleLive == 0);
        if (!useMock && visibleLive == 0) {
            return;
        }
        if (useMock) {
            ensureMockData();
        }
        PotionEntry[] source = useMock ? mockEntries : liveEntries;
        int sourceCount = useMock ? mockEntries.length : liveCount;

        String mode = state != null && state.potionDisplayMode != null ? state.potionDisplayMode : "Full";
        int blinkThreshold = state != null ? state.potionBlinkThreshold : 10;
        boolean reversed = state != null && state.potionReversedText;
        boolean hideBg = state != null && state.hideBackground;

        boolean isCompact = "Compact".equalsIgnoreCase(mode);
        boolean isBars = "Duration Bars".equalsIgnoreCase(mode);

        int barW = 46;
        int rowH = isCompact ? 18 : 20;
        int shown = 0;
        int maxContentW = 0;
        for (int i = 0; i < sourceCount; i++) {
            PotionEntry entry = source[i];
            if (!useMock && hideAmbient && entry.ambient) {
                continue;
            }
            shown++;
            int timerW = font.width(entry.timerText);
            if (isCompact) {
                maxContentW = Math.max(maxContentW, 16 + 5 + timerW);
            } else if (isBars) {
                maxContentW = Math.max(maxContentW, 16 + 5 + barW + 5 + timerW);
            } else {
                int textW = Math.max(font.width(entry.nameWithAmp), timerW);
                maxContentW = Math.max(maxContentW, 16 + 5 + textW);
            }
        }
        if (shown == 0) {
            return;
        }

        int w = maxContentW + 10;
        int h = shown * rowH + 6;
        if (!forceMock) {
            lastWidth = w;
            lastHeight = h;
        }

        if (!hideBg) {
            Theme.drawBorderedRect(
                    g,
                    x,
                    y,
                    w,
                    h,
                    Theme.withAlpha(Theme.HUD_BG, alpha),
                    Theme.withAlpha(Theme.BORDER, alpha)
            );
        }

        boolean blinkPhaseBright = ((System.currentTimeMillis() / 350L) & 1L) == 0L;
        int iconTint = Theme.withAlpha(0xFFFFFFFF, alpha);
        int ry = y + 3;

        for (int i = 0; i < sourceCount; i++) {
            PotionEntry entry = source[i];
            if (!useMock && hideAmbient && entry.ambient) {
                continue;
            }
            int timerColor = timerColorFor(entry, blinkThreshold, blinkPhaseBright);
            int iconX = reversed ? (x + w - 5 - 16) : (x + 5);
            int iconY = ry + (rowH - 16) / 2;

            if (entry.sprite != null) {
                g.blitSprite(GuiPipeline.TEXTURED, entry.sprite, iconX, iconY, 16, 16, iconTint);
            }

            if (isCompact) {
                int tw = font.width(entry.timerText);
                int tx = reversed ? (iconX - 5 - tw) : (iconX + 21);
                g.text(font, entry.timerText, tx, ry + (rowH - 8) / 2, Theme.withAlpha(timerColor, alpha), true);
            } else if (isBars) {
                float ratio = entry.infinite
                        ? 1.0f
                        : Math.max(0.0f, Math.min(1.0f, (float) entry.durationTicks / Math.max(1, entry.maxDurationTicks)));
                int tw = font.width(entry.timerText);
                if (!reversed) {
                    int bx = iconX + 21;
                    int by = ry + (rowH - 4) / 2;
                    drawProgressBar(g, bx, by, barW, 4, ratio, entry.effectColor, alpha);
                    g.text(font, entry.timerText, bx + barW + 5, ry + (rowH - 8) / 2, Theme.withAlpha(timerColor, alpha), true);
                } else {
                    int bx = iconX - 5 - barW;
                    int by = ry + (rowH - 4) / 2;
                    drawProgressBar(g, bx, by, barW, 4, ratio, entry.effectColor, alpha);
                    g.text(font, entry.timerText, bx - 5 - tw, ry + (rowH - 8) / 2, Theme.withAlpha(timerColor, alpha), true);
                }
            } else {
                int nameW = font.width(entry.nameWithAmp);
                int timerW = font.width(entry.timerText);
                int nameX = reversed ? (iconX - 5 - nameW) : (iconX + 21);
                int timerX = reversed ? (iconX - 5 - timerW) : (iconX + 21);
                g.text(font, entry.nameWithAmp, nameX, ry + 2, Theme.withAlpha(Theme.TEXT_PRIMARY, alpha), true);
                g.text(font, entry.timerText, timerX, ry + 11, Theme.withAlpha(timerColor, alpha), true);
            }

            ry += rowH;
        }
    }

    public void renderPreviewInBox(
            GuiGraphicsExtractor g,
            Font font,
            int boxX,
            int boxY,
            int boxW,
            int boxH,
            ProfileConfig.ModuleState state
    ) {
        ensureMockData();
        int[] dims = measureMock(font, state);
        int drawX = boxX + (boxW - dims[0]) / 2;
        int drawY = boxY + (boxH - dims[1]) / 2;
        render(g, font, state, drawX, drawY, 1.0f, false, true);
    }

    private int[] measureMock(Font font, ProfileConfig.ModuleState state) {
        String mode = state != null && state.potionDisplayMode != null ? state.potionDisplayMode : "Full";
        boolean isCompact = "Compact".equalsIgnoreCase(mode);
        boolean isBars = "Duration Bars".equalsIgnoreCase(mode);
        int barW = 46;
        int rowH = isCompact ? 18 : 20;
        int maxContentW = 0;
        for (PotionEntry entry : mockEntries) {
            int timerW = font.width(entry.timerText);
            if (isCompact) {
                maxContentW = Math.max(maxContentW, 16 + 5 + timerW);
            } else if (isBars) {
                maxContentW = Math.max(maxContentW, 16 + 5 + barW + 5 + timerW);
            } else {
                maxContentW = Math.max(maxContentW, 16 + 5 + Math.max(font.width(entry.nameWithAmp), timerW));
            }
        }
        return new int[]{maxContentW + 10, mockEntries.length * rowH + 6};
    }

    private static int countVisible(PotionEntry[] entries, int count, boolean hideAmbient) {
        int visible = 0;
        for (int i = 0; i < count; i++) {
            if (!hideAmbient || !entries[i].ambient) {
                visible++;
            }
        }
        return visible;
    }

    private static int timerColorFor(PotionEntry entry, int blinkThresholdSec, boolean blinkPhaseBright) {
        if (entry.infinite) {
            return TIMER_AQUA;
        }
        int secs = entry.cachedSeconds;
        if (blinkThresholdSec > 0 && secs <= blinkThresholdSec) {
            return blinkPhaseBright ? TIMER_RED_BRIGHT : TIMER_RED_DIM;
        }
        if (secs <= 30) {
            return TIMER_GOLD;
        }
        return TIMER_WHITE;
    }

    private static void drawProgressBar(
            GuiGraphicsExtractor g,
            int x,
            int y,
            int w,
            int h,
            float ratio,
            int color,
            float alpha
    ) {
        g.fill(x, y, x + w, y + h, Theme.withAlpha(0xCC09090B, alpha));
        int fillW = Math.max(ratio > 0.0f ? 1 : 0, Math.round(w * ratio));
        g.fill(x, y, x + fillW, y + h, Theme.withAlpha(color, alpha));
    }

    private static String toRoman(int level) {
        if (level >= 1 && level < ROMAN.length) {
            return ROMAN[level];
        }
        return Integer.toString(level);
    }
}
