package io.deostone.client.hud;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiElement;
import net.minecraft.client.render.Window;
import net.minecraft.client.render.platform.GlStateManager;
import net.minecraft.client.resource.language.I18n;
import net.minecraft.entity.living.effect.StatusEffectInstance;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;

import java.util.Collection;

/**
 * Zero-allocation dirty-flag bottom-left Combat Status HUD.
 * Displays worn armor durability (numeric + percent) and active potion timers,
 * rebuilding text only when inventory armor or active status effects change.
 */
public final class HudCombatStatusRenderer {
    private static final int COL_BG = 0xB8111113;
    private static final int COL_BORDER = 0xFF27272A;
    private static final int COL_TEXT = 0xFFEAEAEA;
    private static final int COL_WARN = 0xFFE5A93B;
    private static final int COL_LOW = 0xFFC93B3B;

    private static final int MAX_ARMOR = 4;
    private static final int MAX_EFFECTS = 16;
    private static final char[] SLOT_TAGS = {'B', 'L', 'C', 'H'};
    private static final String[] AMPLIFIER_LABELS = {"", " II", " III", " IV", " V"};

    private final Item[] cachedArmorItem = new Item[MAX_ARMOR];
    private final int[] cachedArmorDmg = new int[MAX_ARMOR];
    private final int[] cachedArmorMax = new int[MAX_ARMOR];
    private final String[] armorLines = new String[MAX_ARMOR];
    private final int[] armorColors = new int[MAX_ARMOR];
    private int armorLineCount = 0;

    private final int[] cachedEffectId = new int[MAX_EFFECTS];
    private final int[] cachedEffectAmp = new int[MAX_EFFECTS];
    private final int[] cachedEffectSecs = new int[MAX_EFFECTS];
    private final String[] effectLines = new String[MAX_EFFECTS];
    private int cachedEffectCount = -1;
    private int effectLineCount = 0;

    private final StringBuilder sb = new StringBuilder(48);
    private int cachedWidth = 0;
    private int cachedHeight = 0;
    private boolean initialized = false;
    private boolean cachedShowArmor = true;
    private boolean cachedShowPotions = true;

    public HudCombatStatusRenderer() {
        for (int i = 0; i < MAX_ARMOR; i++) {
            cachedArmorDmg[i] = Integer.MIN_VALUE;
            cachedArmorMax[i] = Integer.MIN_VALUE;
        }
        for (int i = 0; i < MAX_EFFECTS; i++) {
            cachedEffectId[i] = -1;
            cachedEffectAmp[i] = -1;
            cachedEffectSecs[i] = -1;
        }
    }

    public void render(Minecraft mc, Window window) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (!profile.hudCombatStatus || mc.player == null || mc.textRenderer == null) {
            return;
        }

        boolean toggleDelta = profile.combatShowArmor != cachedShowArmor
                || profile.combatShowPotions != cachedShowPotions;
        boolean delta = !initialized
                || toggleDelta
                || (profile.combatShowArmor && checkArmorDelta(mc))
                || (profile.combatShowPotions && checkEffectsDelta(mc));
        if (delta) {
            cachedShowArmor = profile.combatShowArmor;
            cachedShowPotions = profile.combatShowPotions;
            rebuildLines(mc, profile);
            initialized = true;
        }

        int totalLines = armorLineCount + effectLineCount;
        if (totalLines == 0) {
            return;
        }

        int boxW = cachedWidth + 10;
        int boxH = cachedHeight;
        float scale = HudScale.widgetScale(mc, window);
        int effW = Math.round(boxW * scale);
        int effH = Math.round(boxH * scale);
        int scaledW = (int) window.getScaledWidth();
        int scaledH = (int) window.getScaledHeight();

        int x = clamp(Math.round(profile.combatAnchorX * (float) scaledW), 2, Math.max(2, scaledW - effW - 2));
        int y = clamp(Math.round(profile.combatAnchorY * (float) scaledH), 2, Math.max(2, scaledH - effH - 2));

        drawBox(mc, x, y, boxW, boxH, scale, false);
    }

    public int[] measureAndRenderPreview(Minecraft mc, Window window, int x, int y, boolean selected) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (mc.player != null) {
            boolean toggleDelta = profile.combatShowArmor != cachedShowArmor
                    || profile.combatShowPotions != cachedShowPotions;
            boolean delta = !initialized
                    || toggleDelta
                    || (profile.combatShowArmor && checkArmorDelta(mc))
                    || (profile.combatShowPotions && checkEffectsDelta(mc));
            if (delta) {
                cachedShowArmor = profile.combatShowArmor;
                cachedShowPotions = profile.combatShowPotions;
                rebuildLines(mc, profile);
                initialized = true;
            }
        }
        float scale = HudScale.widgetScale(mc, window);
        if (armorLineCount + effectLineCount == 0) {
            String sampleArmor = profile.combatShowArmor ? "H 342 (94%) | C 498 (94%)" : "";
            String samplePotion = profile.combatShowPotions ? "Speed II 02:45" : "";
            if (sampleArmor.isEmpty() && samplePotion.isEmpty()) {
                sampleArmor = "Combat Status (OFF)";
            }
            int w = Math.max(mc.textRenderer.getWidth(sampleArmor), mc.textRenderer.getWidth(samplePotion)) + 10;
            int h = (!sampleArmor.isEmpty() && !samplePotion.isEmpty()) ? 24 : 14;
            int effW = Math.round(w * scale);
            int effH = Math.round(h * scale);
            if (x >= -effW && y >= -effH) {
                int bg = selected ? 0xD02A1515 : COL_BG;
                int border = selected ? 0xFFC93B3B : COL_BORDER;
                GlStateManager.pushMatrix();
                GlStateManager.translatef((float) x, (float) y, 0.0f);
                if (scale != 1.0f) {
                    GlStateManager.scalef(scale, scale, 1.0f);
                }
                GuiElement.fill(0, 0, w, h, bg);
                drawBorder(0, 0, w, h, border);
                if (!sampleArmor.isEmpty() && !samplePotion.isEmpty()) {
                    mc.textRenderer.drawWithShadow(sampleArmor, 5, 4, COL_TEXT);
                    mc.textRenderer.drawWithShadow(samplePotion, 5, 14, COL_TEXT);
                } else {
                    String single = !sampleArmor.isEmpty() ? sampleArmor : samplePotion;
                    mc.textRenderer.drawWithShadow(single, 5, 3, COL_TEXT);
                }
                GlStateManager.popMatrix();
            }
            return new int[]{effW, effH};
        }
        int boxW = cachedWidth + 10;
        int boxH = cachedHeight;
        int effW = Math.round(boxW * scale);
        int effH = Math.round(boxH * scale);
        if (x >= -effW && y >= -effH) {
            drawBox(mc, x, y, boxW, boxH, scale, selected);
        }
        return new int[]{effW, effH};
    }

    private void drawBox(Minecraft mc, int x, int y, int boxW, int boxH, float scale, boolean selected) {
        GlStateManager.pushMatrix();
        GlStateManager.translatef((float) x, (float) y, 0.0f);
        if (scale != 1.0f) {
            GlStateManager.scalef(scale, scale, 1.0f);
        }
        GuiElement.fill(0, 0, boxW, boxH, selected ? 0xD02A1515 : COL_BG);
        drawBorder(0, 0, boxW, boxH, selected ? 0xFFC93B3B : COL_BORDER);

        int lineY = 4;
        for (int i = 0; i < armorLineCount; i++) {
            mc.textRenderer.drawWithShadow(armorLines[i], 5, lineY, armorColors[i]);
            lineY += 10;
        }
        for (int i = 0; i < effectLineCount; i++) {
            mc.textRenderer.drawWithShadow(effectLines[i], 5, lineY, COL_TEXT);
            lineY += 10;
        }
        GlStateManager.popMatrix();
    }

    private boolean checkArmorDelta(Minecraft mc) {
        ItemStack[] armor = mc.player.inventory.armor;
        boolean changed = false;
        for (int i = 0; i < MAX_ARMOR; i++) {
            ItemStack stack = armor != null && i < armor.length ? armor[i] : null;
            Item item = stack != null ? stack.getItem() : null;
            int dmg = stack != null ? stack.getDamage() : -1;
            int max = stack != null ? stack.getMaxDamage() : -1;
            if (item != cachedArmorItem[i] || dmg != cachedArmorDmg[i] || max != cachedArmorMax[i]) {
                cachedArmorItem[i] = item;
                cachedArmorDmg[i] = dmg;
                cachedArmorMax[i] = max;
                changed = true;
            }
        }
        return changed;
    }

    private boolean checkEffectsDelta(Minecraft mc) {
        Collection<StatusEffectInstance> effects = mc.player.getStatusEffects();
        int count = 0;
        boolean changed = false;
        for (StatusEffectInstance inst : effects) {
            if (count >= MAX_EFFECTS) {
                break;
            }
            int id = inst.getId();
            int amp = inst.getAmplifier();
            int secs = Math.max(0, inst.getDuration() / 20);
            if (id != cachedEffectId[count] || amp != cachedEffectAmp[count] || secs != cachedEffectSecs[count]) {
                cachedEffectId[count] = id;
                cachedEffectAmp[count] = amp;
                cachedEffectSecs[count] = secs;
                changed = true;
            }
            count++;
        }
        if (count != cachedEffectCount) {
            cachedEffectCount = count;
            changed = true;
        }
        return changed;
    }

    private void rebuildLines(Minecraft mc, ProfileConfig profile) {
        int maxW = 0;

        armorLineCount = 0;
        ItemStack[] armor = profile.combatShowArmor && mc.player != null && mc.player.inventory != null
                ? mc.player.inventory.armor
                : null;
        if (armor != null) {
            for (int slot = MAX_ARMOR - 1; slot >= 0; slot--) {
                ItemStack stack = slot < armor.length ? armor[slot] : null;
                if (stack == null || !stack.isDamageable()) {
                    continue;
                }
                int max = stack.getMaxDamage();
                if (max <= 0) {
                    continue;
                }
                int rem = Math.max(0, max - stack.getDamage());
                int pct = Math.round(rem * 100.0f / (float) max);

                sb.setLength(0);
                sb.append(SLOT_TAGS[slot]).append(' ').append(rem).append(" (").append(pct).append("%)");
                String line = sb.toString();
                armorLines[armorLineCount] = line;
                armorColors[armorLineCount] = pct < 25 ? COL_LOW : (pct < 50 ? COL_WARN : COL_TEXT);
                armorLineCount++;

                int w = mc.textRenderer.getWidth(line);
                if (w > maxW) {
                    maxW = w;
                }
            }
        }

        effectLineCount = 0;
        if (profile.combatShowPotions && mc.player != null) {
            Collection<StatusEffectInstance> effects = mc.player.getStatusEffects();
            for (StatusEffectInstance inst : effects) {
                if (effectLineCount >= MAX_EFFECTS) {
                    break;
                }
                String name = I18n.translate(inst.getName());
                int amp = inst.getAmplifier();
                int secs = Math.max(0, inst.getDuration() / 20);
                int mins = secs / 60;
                int remSecs = secs % 60;

                sb.setLength(0);
                sb.append(name);
                if (amp > 0) {
                    if (amp < AMPLIFIER_LABELS.length) {
                        sb.append(AMPLIFIER_LABELS[amp]);
                    } else {
                        sb.append(' ').append(amp + 1);
                    }
                }
                sb.append(' ');
                if (mins < 10) {
                    sb.append('0');
                }
                sb.append(mins).append(':');
                if (remSecs < 10) {
                    sb.append('0');
                }
                sb.append(remSecs);

                String line = sb.toString();
                effectLines[effectLineCount++] = line;
                int w = mc.textRenderer.getWidth(line);
                if (w > maxW) {
                    maxW = w;
                }
            }
        }

        int totalLines = armorLineCount + effectLineCount;
        cachedWidth = maxW;
        cachedHeight = totalLines == 0 ? 0 : totalLines * 10 + 6;
    }

    private static void drawBorder(int x, int y, int w, int h, int color) {
        GuiElement.fill(x, y, x + w, y + 1, color);
        GuiElement.fill(x, y + h - 1, x + w, y + h, color);
        GuiElement.fill(x, y, x + 1, y + h, color);
        GuiElement.fill(x + w - 1, y, x + w, y + h, color);
    }

    private static int clamp(int val, int min, int max) {
        if (val < min) {
            return min;
        }
        return Math.min(val, max);
    }
}
