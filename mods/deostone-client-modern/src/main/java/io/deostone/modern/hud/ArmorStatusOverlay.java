package io.deostone.modern.hud;

import io.deostone.modern.config.ProfileConfig;
import io.deostone.modern.ui.Theme;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.core.component.DataComponents;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;

/**
 * Zero-allocation Armor Status HUD overlay with Stat-Dense and Vanilla Hotbar layouts.
 * Tick data is refreshed in ClientTickEvents.END_CLIENT_TICK to avoid per-frame allocations.
 */
public final class ArmorStatusOverlay {
    public static final String[] LAYOUTS = {"Stat-Dense", "Vanilla Hotbar"};
    public static final String[] DURABILITY_FORMATS = {"Bar Only", "Raw", "Percent", "Current / Max", "Bar + Percent"};
    public static final String[] ORIENTATIONS = {"Vertical", "Horizontal"};

    private static final EquipmentSlot[] ARMOR_SLOTS = {
            EquipmentSlot.HEAD,
            EquipmentSlot.CHEST,
            EquipmentSlot.LEGS,
            EquipmentSlot.FEET
    };

    private static final int TIER_WHITE = 0xFFFFFFFF;
    private static final int TIER_GREEN = 0xFF55FF55;
    private static final int TIER_YELLOW = 0xFFFFFF55;
    private static final int TIER_ORANGE = 0xFFFFAA00;
    private static final int TIER_RED = 0xFFFF5555;
    private static final int TIER_DARK_RED = 0xFFAA0000;
    private static final int ALERT_BADGE_RED = 0xFFFF3333;

    private static final class SlotData {
        ItemStack stack = ItemStack.EMPTY;
        boolean present = false;
        boolean unbreakable = false;
        boolean damageable = false;
        int current = 0;
        int max = 0;
        int percent = 100;
        boolean lowAlert = false;

        int lastCurrent = Integer.MIN_VALUE;
        int lastMax = Integer.MIN_VALUE;
        String cachedRaw = "";
        String cachedPercent = "";
        String cachedCurrentMax = "";

        void updateFromStack(ItemStack s) {
            if (s == null || s.isEmpty()) {
                stack = ItemStack.EMPTY;
                present = false;
                unbreakable = false;
                damageable = false;
                current = 0;
                max = 0;
                percent = 100;
                lowAlert = false;
                return;
            }
            stack = s;
            present = true;
            boolean hasUnbreakable = s.has(DataComponents.UNBREAKABLE);
            int maxDmg = s.getMaxDamage();
            if (hasUnbreakable || !s.isDamageableItem() || maxDmg <= 0) {
                unbreakable = true;
                damageable = false;
                current = 0;
                max = 0;
                percent = 100;
                lowAlert = false;
                return;
            }
            unbreakable = false;
            damageable = true;
            int rem = Math.max(0, maxDmg - s.getDamageValue());
            updateNumbers(rem, maxDmg);
        }

        void setMock(ItemStack s, boolean isUnbreakable, int rem, int maxDmg) {
            stack = s;
            present = true;
            unbreakable = isUnbreakable;
            damageable = !isUnbreakable && maxDmg > 0;
            if (damageable) {
                updateNumbers(rem, maxDmg);
            } else {
                current = 0;
                max = 0;
                percent = 100;
                lowAlert = false;
            }
        }

        private void updateNumbers(int rem, int maxDmg) {
            current = rem;
            max = maxDmg;
            percent = Math.max(0, Math.min(100, Math.round((rem * 100.0f) / maxDmg)));
            lowAlert = percent <= 10 || rem <= 10;
            if (rem != lastCurrent || maxDmg != lastMax) {
                lastCurrent = rem;
                lastMax = maxDmg;
                cachedRaw = Integer.toString(rem);
                cachedPercent = percent + "%";
                cachedCurrentMax = rem + "/" + maxDmg;
            }
        }
    }

    private final SlotData[] liveSlots = {new SlotData(), new SlotData(), new SlotData(), new SlotData()};
    private final SlotData[] mockSlots = {new SlotData(), new SlotData(), new SlotData(), new SlotData()};
    private boolean mockInitialized = false;
    private int livePresentCount = 0;

    private int lastWidth = 64;
    private int lastHeight = 76;

    public void updateTick(Minecraft mc) {
        LocalPlayer player = mc.player;
        int count = 0;
        if (player == null) {
            for (SlotData slot : liveSlots) {
                slot.updateFromStack(ItemStack.EMPTY);
            }
            livePresentCount = 0;
            return;
        }
        for (int i = 0; i < ARMOR_SLOTS.length; i++) {
            ItemStack stack = player.getItemBySlot(ARMOR_SLOTS[i]);
            liveSlots[i].updateFromStack(stack);
            if (liveSlots[i].present) {
                count++;
            }
        }
        livePresentCount = count;
    }

    private void ensureMockData() {
        if (mockInitialized) {
            return;
        }
        mockInitialized = true;
        mockSlots[0].setMock(new ItemStack(Items.NETHERITE_HELMET), true, 407, 407);
        mockSlots[1].setMock(new ItemStack(Items.DIAMOND_CHESTPLATE), false, 449, 528);
        mockSlots[2].setMock(new ItemStack(Items.NETHERITE_LEGGINGS), false, 211, 555);
        ItemStack lowBoots = new ItemStack(Items.DIAMOND_BOOTS);
        lowBoots.setDamageValue(Math.max(0, lowBoots.getMaxDamage() - 9));
        mockSlots[3].setMock(lowBoots, false, 9, 429);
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
        boolean useMock = forceMock || (editorPreview && livePresentCount == 0);
        if (!useMock && livePresentCount == 0) {
            return;
        }
        if (useMock) {
            ensureMockData();
        }
        SlotData[] source = useMock ? mockSlots : liveSlots;

        String layout = state != null && state.armorLayout != null ? state.armorLayout : "Stat-Dense";
        String format = state != null && state.armorDurabilityFormat != null ? state.armorDurabilityFormat : "Percent";
        String orientation = state != null && state.armorOrientation != null ? state.armorOrientation : "Vertical";
        boolean hideUnbreakable = state == null || state.armorHideUnbreakable;
        boolean lowAlertEnabled = state == null || state.armorLowDurabilityAlert;
        boolean hideBg = state != null && state.hideBackground;

        boolean horizontal = "Horizontal".equalsIgnoreCase(orientation);
        boolean hotbar = "Vanilla Hotbar".equalsIgnoreCase(layout);

        if (hotbar) {
            renderHotbar(g, font, source, x, y, alpha, horizontal, format, hideUnbreakable, lowAlertEnabled, hideBg, forceMock);
        } else {
            renderStatDense(g, font, source, x, y, alpha, horizontal, format, hideUnbreakable, lowAlertEnabled, hideBg, forceMock);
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
        int[] dims = measure(font, mockSlots, state);
        int drawX = boxX + (boxW - dims[0]) / 2;
        int drawY = boxY + (boxH - dims[1]) / 2;
        render(g, font, state, drawX, drawY, 1.0f, false, true);
    }

    private void renderStatDense(
            GuiGraphicsExtractor g,
            Font font,
            SlotData[] source,
            int x,
            int y,
            float alpha,
            boolean horizontal,
            String format,
            boolean hideUnbreakable,
            boolean lowAlertEnabled,
            boolean hideBg,
            boolean previewOnly
    ) {
        boolean showBar = "Bar Only".equalsIgnoreCase(format) || "Bar + Percent".equalsIgnoreCase(format);
        boolean showText = !"Bar Only".equalsIgnoreCase(format);
        int barW = 24;

        int count = 0;
        int maxTextW = 0;
        for (SlotData slot : source) {
            if (!slot.present) {
                continue;
            }
            count++;
            if (showText) {
                String txt = textFor(slot, format, hideUnbreakable);
                if (!txt.isEmpty()) {
                    maxTextW = Math.max(maxTextW, font.width(txt));
                }
            }
        }
        if (count == 0) {
            return;
        }

        int w;
        int h;
        if (!horizontal) {
            int contentW = 16;
            if (showBar) {
                contentW += 4 + barW;
            }
            if (showText && maxTextW > 0) {
                contentW += 4 + maxTextW;
            }
            w = contentW + 8;
            h = count * 18 + 6;
        } else {
            int cellW = 18;
            if (showText && maxTextW > 0) {
                cellW = Math.max(cellW, maxTextW + 4);
            }
            if (showBar) {
                cellW = Math.max(cellW, barW + 2);
            }
            w = count * (cellW + 2) + 6;
            h = 18 + (showBar ? 5 : 0) + (showText ? 10 : 0) + 4;
        }

        if (!previewOnly) {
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

        if (!horizontal) {
            int ry = y + 4;
            for (SlotData slot : source) {
                if (!slot.present) {
                    continue;
                }
                int iconX = x + 4;
                g.item(slot.stack, iconX, ry);
                if (lowAlertEnabled && slot.lowAlert) {
                    drawAlertBadge(g, font, iconX + 11, ry - 1, alpha);
                }

                int cx = iconX + 20;
                int color = colorFor(slot, lowAlertEnabled);
                if (showBar && shouldShowDurability(slot, hideUnbreakable)) {
                    drawDurabilityBar(g, cx, ry + 6, barW, 3, slot, color, alpha);
                    cx += barW + 4;
                }
                if (showText) {
                    String txt = textFor(slot, format, hideUnbreakable);
                    if (!txt.isEmpty()) {
                        g.text(font, txt, cx, ry + 4, Theme.withAlpha(color, alpha), true);
                    }
                }
                ry += 18;
            }
        } else {
            int cellW = 18;
            if (showText && maxTextW > 0) {
                cellW = Math.max(cellW, maxTextW + 4);
            }
            if (showBar) {
                cellW = Math.max(cellW, barW + 2);
            }
            int cx = x + 4;
            for (SlotData slot : source) {
                if (!slot.present) {
                    continue;
                }
                int iconX = cx + (cellW - 16) / 2;
                int iconY = y + 3;
                g.item(slot.stack, iconX, iconY);
                if (lowAlertEnabled && slot.lowAlert) {
                    drawAlertBadge(g, font, iconX + 11, iconY - 1, alpha);
                }

                int color = colorFor(slot, lowAlertEnabled);
                int curY = iconY + 17;
                if (showBar && shouldShowDurability(slot, hideUnbreakable)) {
                    int bx = cx + (cellW - barW) / 2;
                    drawDurabilityBar(g, bx, curY, barW, 3, slot, color, alpha);
                    curY += 5;
                }
                if (showText) {
                    String txt = textFor(slot, format, hideUnbreakable);
                    if (!txt.isEmpty()) {
                        g.centeredText(font, txt, cx + cellW / 2, curY, Theme.withAlpha(color, alpha));
                    }
                }
                cx += cellW + 2;
            }
        }
    }

    private void renderHotbar(
            GuiGraphicsExtractor g,
            Font font,
            SlotData[] source,
            int x,
            int y,
            float alpha,
            boolean horizontal,
            String format,
            boolean hideUnbreakable,
            boolean lowAlertEnabled,
            boolean hideBg,
            boolean previewOnly
    ) {
        int slotSize = 20;
        int gap = 2;
        int pad = 3;
        int w = horizontal ? (4 * slotSize + 3 * gap + pad * 2) : (slotSize + pad * 2);
        int h = horizontal ? (slotSize + pad * 2) : (4 * slotSize + 3 * gap + pad * 2);

        if (!previewOnly) {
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

        for (int i = 0; i < 4; i++) {
            SlotData slot = source[i];
            int sx = horizontal ? (x + pad + i * (slotSize + gap)) : (x + pad);
            int sy = horizontal ? (y + pad) : (y + pad + i * (slotSize + gap));

            if (!hideBg) {
                int slotBorder = (lowAlertEnabled && slot.present && slot.lowAlert)
                        ? Theme.withAlpha(ALERT_BADGE_RED, alpha)
                        : Theme.withAlpha(Theme.BORDER, alpha);
                Theme.drawBorderedRect(g, sx, sy, slotSize, slotSize, Theme.withAlpha(0x88111115, alpha), slotBorder);
            }

            if (!slot.present) {
                continue;
            }
            g.item(slot.stack, sx + 2, sy + 2);
            if (shouldShowDurability(slot, hideUnbreakable)) {
                int color = colorFor(slot, lowAlertEnabled);
                drawDurabilityBar(g, sx + 3, sy + slotSize - 4, slotSize - 6, 2, slot, color, alpha);
            }
            if (lowAlertEnabled && slot.lowAlert) {
                drawAlertBadge(g, font, sx + slotSize - 6, sy + 1, alpha);
            }
        }
    }

    private int[] measure(Font font, SlotData[] source, ProfileConfig.ModuleState state) {
        String layout = state != null && state.armorLayout != null ? state.armorLayout : "Stat-Dense";
        String format = state != null && state.armorDurabilityFormat != null ? state.armorDurabilityFormat : "Percent";
        String orientation = state != null && state.armorOrientation != null ? state.armorOrientation : "Vertical";
        boolean hideUnbreakable = state == null || state.armorHideUnbreakable;
        boolean horizontal = "Horizontal".equalsIgnoreCase(orientation);

        if ("Vanilla Hotbar".equalsIgnoreCase(layout)) {
            int slotSize = 20;
            int gap = 2;
            int pad = 3;
            int w = horizontal ? (4 * slotSize + 3 * gap + pad * 2) : (slotSize + pad * 2);
            int h = horizontal ? (slotSize + pad * 2) : (4 * slotSize + 3 * gap + pad * 2);
            return new int[]{w, h};
        }

        boolean showBar = "Bar Only".equalsIgnoreCase(format) || "Bar + Percent".equalsIgnoreCase(format);
        boolean showText = !"Bar Only".equalsIgnoreCase(format);
        int barW = 24;
        int count = 0;
        int maxTextW = 0;
        for (SlotData slot : source) {
            if (!slot.present) {
                continue;
            }
            count++;
            if (showText) {
                String txt = textFor(slot, format, hideUnbreakable);
                if (!txt.isEmpty()) {
                    maxTextW = Math.max(maxTextW, font.width(txt));
                }
            }
        }
        if (count == 0) {
            return new int[]{64, 24};
        }
        if (!horizontal) {
            int contentW = 16 + (showBar ? 4 + barW : 0) + (showText && maxTextW > 0 ? 4 + maxTextW : 0);
            return new int[]{contentW + 8, count * 18 + 6};
        }
        int cellW = Math.max(18, Math.max(showText ? maxTextW + 4 : 0, showBar ? barW + 2 : 0));
        return new int[]{count * (cellW + 2) + 6, 18 + (showBar ? 5 : 0) + (showText ? 10 : 0) + 4};
    }

    private static boolean shouldShowDurability(SlotData slot, boolean hideUnbreakable) {
        if (slot.unbreakable) {
            return !hideUnbreakable;
        }
        return slot.damageable;
    }

    private static String textFor(SlotData slot, String format, boolean hideUnbreakable) {
        if (slot.unbreakable) {
            return hideUnbreakable ? "" : "∞";
        }
        if (!slot.damageable) {
            return "";
        }
        return switch (format) {
            case "Raw" -> slot.cachedRaw;
            case "Current / Max" -> slot.cachedCurrentMax;
            case "Percent", "Bar + Percent" -> slot.cachedPercent;
            default -> "";
        };
    }

    private static int colorFor(SlotData slot, boolean lowAlertEnabled) {
        if (slot.unbreakable) {
            return 0xFF55FFFF;
        }
        if (!lowAlertEnabled) {
            return Theme.TEXT_PRIMARY;
        }
        if (slot.lowAlert) {
            return TIER_DARK_RED;
        }
        if (slot.percent <= 25) {
            return TIER_RED;
        }
        if (slot.percent <= 45) {
            return TIER_ORANGE;
        }
        if (slot.percent <= 65) {
            return TIER_YELLOW;
        }
        if (slot.percent <= 85) {
            return TIER_GREEN;
        }
        return TIER_WHITE;
    }

    private static void drawDurabilityBar(
            GuiGraphicsExtractor g,
            int x,
            int y,
            int w,
            int h,
            SlotData slot,
            int color,
            float alpha
    ) {
        g.fill(x, y, x + w, y + h, Theme.withAlpha(0xCC09090B, alpha));
        float ratio = slot.unbreakable ? 1.0f : (slot.max > 0 ? Math.max(0.0f, Math.min(1.0f, (float) slot.current / slot.max)) : 0.0f);
        int fillW = Math.max(ratio > 0.0f ? 1 : 0, Math.round(w * ratio));
        g.fill(x, y, x + fillW, y + h, Theme.withAlpha(color, alpha));
    }

    private static void drawAlertBadge(GuiGraphicsExtractor g, Font font, int x, int y, float alpha) {
        g.fill(x - 1, y, x + 5, y + 8, Theme.withAlpha(0xDD140808, alpha));
        g.text(font, "!", x + 1, y, Theme.withAlpha(ALERT_BADGE_RED, alpha), true);
    }
}
