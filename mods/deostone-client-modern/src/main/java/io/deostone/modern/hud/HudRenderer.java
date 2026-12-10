package io.deostone.modern.hud;

import io.deostone.modern.config.ProfileConfig;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import io.deostone.modern.ui.Theme;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.multiplayer.PlayerInfo;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Holder;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.effect.MobEffectInstance;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.biome.Biome;

import java.util.Collection;

public final class HudRenderer {
    private static final EquipmentSlot[] ARMOR_SLOTS = {
            EquipmentSlot.HEAD,
            EquipmentSlot.CHEST,
            EquipmentSlot.LEGS,
            EquipmentSlot.FEET
    };
    private static final int[] SAMPLE_DURABILITY_PCT = {96, 88, 92, 84};
    private static final String[] SAMPLE_POTIONS = {"Speed II 1:42", "Strength 2:15"};
    private static final int TOTEM_WIDTH = 44;
    private static final int TOTEM_HEIGHT = 20;

    private static ItemStack[] sampleArmor;
    private static ItemStack potionIcon;
    private static ItemStack totemIcon;

    private static ItemStack[] getSampleArmor() {
        if (sampleArmor == null) {
            sampleArmor = new ItemStack[]{
                    new ItemStack(Items.DIAMOND_HELMET),
                    new ItemStack(Items.DIAMOND_CHESTPLATE),
                    new ItemStack(Items.DIAMOND_LEGGINGS),
                    new ItemStack(Items.DIAMOND_BOOTS)
            };
        }
        return sampleArmor;
    }

    private static ItemStack getPotionIcon() {
        if (potionIcon == null) {
            potionIcon = new ItemStack(Items.POTION);
        }
        return potionIcon;
    }

    private static ItemStack getTotemIcon() {
        if (totemIcon == null) {
            totemIcon = new ItemStack(Items.TOTEM_OF_UNDYING);
        }
        return totemIcon;
    }

    private final ModuleRegistry registry;
    private final HudTelemetryBuffer telemetryBuffer = new HudTelemetryBuffer();
    private final HudTelemetryBuffer previewTelemetryBuffer = new HudTelemetryBuffer();
    private final KeystrokesOverlay keystrokesOverlay = new KeystrokesOverlay();
    private final KeystrokesOverlay previewKeystrokesOverlay = new KeystrokesOverlay();
    private final ArmorStatusOverlay armorStatusOverlay = new ArmorStatusOverlay();
    private final PotionStatusOverlay potionStatusOverlay = new PotionStatusOverlay();
    private final StringBuilder combatBuf = new StringBuilder(32);

    private int lastTelemetryWidth = 128;
    private int lastTelemetryHeight = 28;
    private int lastCombatWidth = 112;
    private int lastCombatHeight = 58;

    // Tick-sampled telemetry context (updated in ClientTickEvents.END_CLIENT_TICK)
    private int cachedDimKind = HudTelemetryBuffer.DIM_OTHER;
    private ResourceKey<Biome> cachedBiomeKey = null;
    private String cachedBiomeName = "";
    private int cachedBiomeX = Integer.MIN_VALUE;
    private int cachedBiomeY = Integer.MIN_VALUE;
    private int cachedBiomeZ = Integer.MIN_VALUE;

    public HudRenderer(ModuleRegistry registry) {
        this.registry = registry;
    }

    public void onClientTick(Minecraft mc) {
        armorStatusOverlay.updateTick(mc);
        potionStatusOverlay.updateTick(mc);
        updateTelemetryTick(mc);
    }

    private void updateTelemetryTick(Minecraft mc) {
        if (mc.player == null || mc.level == null) {
            cachedDimKind = HudTelemetryBuffer.DIM_OTHER;
            cachedBiomeKey = null;
            cachedBiomeName = "";
            return;
        }
        ResourceKey<Level> dim = mc.level.dimension();
        if (Level.OVERWORLD.equals(dim)) {
            cachedDimKind = HudTelemetryBuffer.DIM_OVERWORLD;
        } else if (Level.NETHER.equals(dim)) {
            cachedDimKind = HudTelemetryBuffer.DIM_NETHER;
        } else {
            cachedDimKind = HudTelemetryBuffer.DIM_OTHER;
        }

        DeostoneModule telemetry = registry.get(ModuleRegistry.HUD_TELEMETRY);
        if (telemetry == null || !telemetry.isEnabled() || !telemetry.state().showBiome) {
            return;
        }
        BlockPos pos = mc.player.blockPosition();
        if (pos.getX() != cachedBiomeX || pos.getY() != cachedBiomeY || pos.getZ() != cachedBiomeZ || cachedBiomeName.isEmpty()) {
            cachedBiomeX = pos.getX();
            cachedBiomeY = pos.getY();
            cachedBiomeZ = pos.getZ();
            Holder<Biome> holder = mc.level.getBiome(pos);
            ResourceKey<Biome> key = holder.unwrapKey().orElse(null);
            if (key != null && !key.equals(cachedBiomeKey)) {
                cachedBiomeKey = key;
                cachedBiomeName = Component.translatable(key.identifier().toLanguageKey("biome")).getString();
            } else if (key == null) {
                cachedBiomeKey = null;
                cachedBiomeName = "";
            }
        }
    }

    public void renderInGame(GuiGraphicsExtractor g) {
        Minecraft mc = Minecraft.getInstance();
        if (mc.player == null || mc.gui.hud.isHidden()) {
            return;
        }
        if (mc.gui.screen() instanceof HudEditorScreen) {
            return; // HudEditorScreen renders interactive preview boxes
        }

        boolean inF3 = mc.getDebugOverlay().showDebugScreen();

        DeostoneModule telemetry = registry.get(ModuleRegistry.HUD_TELEMETRY);
        if (telemetry != null && telemetry.isEnabled()) {
            renderTelemetry(g, mc, telemetry.state().hudX, telemetry.state().hudY, 1.0f, false);
        }

        DeostoneModule armor = registry.get(ModuleRegistry.ARMOR_STATUS);
        if (armor != null && armor.isEnabled() && !(inF3 && armor.state().hideInF3)) {
            renderArmorStatus(g, mc, armor.state().hudX, armor.state().hudY, 1.0f, false);
        }

        DeostoneModule potion = registry.get(ModuleRegistry.POTION_STATUS);
        if (potion != null && potion.isEnabled() && !(inF3 && potion.state().hideInF3)) {
            renderPotionStatus(g, mc, potion.state().hudX, potion.state().hudY, 1.0f, false);
        }

        DeostoneModule combat = registry.get(ModuleRegistry.HUD_COMBAT_STATUS);
        if (combat != null && combat.isEnabled()) {
            renderCombatStatus(g, mc, combat.state().hudX, combat.state().hudY, 1.0f, false);
        }

        DeostoneModule keystrokes = registry.get(ModuleRegistry.KEYSTROKES);
        if (keystrokes != null && keystrokes.isEnabled()) {
            renderKeystrokes(g, mc, keystrokes.state().hudX, keystrokes.state().hudY, 1.0f, false);
        }

        DeostoneModule totem = registry.get(ModuleRegistry.TOTEM_COUNTER);
        if (totem != null && totem.isEnabled()) {
            renderTotemCounter(g, mc, totem.state().hudX, totem.state().hudY, 1.0f, false);
        }
    }

    public void renderTelemetry(GuiGraphicsExtractor g, Minecraft mc, int x, int y, float alpha, boolean editorPreview) {
        LocalPlayer player = mc.player;
        Font font = mc.font;
        DeostoneModule mod = registry.get(ModuleRegistry.HUD_TELEMETRY);
        boolean showFps = mod == null || mod.state().showFps;
        boolean showPing = mod == null || mod.state().showPing;
        boolean showCoords = mod == null || mod.state().showCoords;
        boolean showNether = mod != null && mod.state().showNetherCoords;
        boolean showBiome = mod != null && mod.state().showBiome;
        boolean hideXyz = mod != null && mod.state().hideXyz;
        boolean showFacing = mod != null && mod.state().showFacing;
        boolean hideBg = mod != null && mod.state().hideBackground;

        int ping = -1;
        if (player != null && mc.getConnection() != null) {
            PlayerInfo info = mc.getConnection().getPlayerInfo(player.getUUID());
            if (info != null) {
                ping = info.getLatency();
            }
        }
        String top = telemetryBuffer.updateTopLine(mc.getFps(), ping, System.currentTimeMillis(), showFps, showPing);
        String pos = player != null
                ? telemetryBuffer.updatePosLine(
                        player.getBlockX(),
                        player.getBlockY(),
                        player.getBlockZ(),
                        player.getYRot(),
                        cachedDimKind,
                        showCoords,
                        showNether,
                        hideXyz,
                        showFacing
                )
                : telemetryBuffer.updatePosLine(
                        0, 0, 0, 0.0f, HudTelemetryBuffer.DIM_OVERWORLD,
                        showCoords, showNether, hideXyz, showFacing
                );
        String biome = showBiome ? (cachedBiomeName.isEmpty() && editorPreview ? "Plains" : cachedBiomeName) : "";

        boolean hasTop = !top.isEmpty();
        boolean hasPos = !pos.isEmpty();
        boolean hasBiome = !biome.isEmpty();
        if (!hasTop && !hasPos && !hasBiome) {
            if (!editorPreview) {
                return;
            }
            top = "Telemetry";
            hasTop = true;
        }

        int lineCount = (hasTop ? 1 : 0) + (hasPos ? 1 : 0) + (hasBiome ? 1 : 0);
        int maxW = Math.max(
                hasTop ? font.width(top) : 0,
                Math.max(hasPos ? font.width(pos) : 0, hasBiome ? font.width(biome) : 0)
        );
        int w = maxW + 12;
        int h = 6 + lineCount * 10;
        lastTelemetryWidth = w;
        lastTelemetryHeight = h;

        drawTelemetryBox(g, font, x, y, w, h, top, pos, biome, hasTop, hasPos, hasBiome, hideBg, alpha);
    }

    public void renderTelemetryPreview(
            GuiGraphicsExtractor g,
            Font font,
            int boxX,
            int boxY,
            int boxW,
            int boxH,
            ProfileConfig.ModuleState state
    ) {
        boolean showFps = state == null || state.showFps;
        boolean showPing = state == null || state.showPing;
        boolean showCoords = state == null || state.showCoords;
        boolean showNether = state != null && state.showNetherCoords;
        boolean showBiome = state != null && state.showBiome;
        boolean hideXyz = state != null && state.hideXyz;
        boolean showFacing = state != null && state.showFacing;
        boolean hideBg = state != null && state.hideBackground;

        String top = previewTelemetryBuffer.updateTopLine(240, 18, System.currentTimeMillis(), showFps, showPing);
        String pos = previewTelemetryBuffer.updatePosLine(
                109, 64, 254, 180.0f, HudTelemetryBuffer.DIM_OVERWORLD,
                showCoords, showNether, hideXyz, showFacing
        );
        String biome = showBiome ? "Plains" : "";

        boolean hasTop = !top.isEmpty();
        boolean hasPos = !pos.isEmpty();
        boolean hasBiome = !biome.isEmpty();
        if (!hasTop && !hasPos && !hasBiome) {
            g.centeredText(font, "Telemetry hidden (enable a line)", boxX + boxW / 2, boxY + (boxH - 8) / 2, Theme.TEXT_SECONDARY);
            return;
        }

        int lineCount = (hasTop ? 1 : 0) + (hasPos ? 1 : 0) + (hasBiome ? 1 : 0);
        int maxW = Math.max(
                hasTop ? font.width(top) : 0,
                Math.max(hasPos ? font.width(pos) : 0, hasBiome ? font.width(biome) : 0)
        );
        int w = maxW + 12;
        int h = 6 + lineCount * 10;
        int drawX = boxX + (boxW - w) / 2;
        int drawY = boxY + (boxH - h) / 2;
        drawTelemetryBox(g, font, drawX, drawY, w, h, top, pos, biome, hasTop, hasPos, hasBiome, hideBg, 1.0f);
    }

    private static void drawTelemetryBox(
            GuiGraphicsExtractor g,
            Font font,
            int x,
            int y,
            int w,
            int h,
            String top,
            String pos,
            String biome,
            boolean hasTop,
            boolean hasPos,
            boolean hasBiome,
            boolean hideBg,
            float alpha
    ) {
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
        int drawY = y + 4;
        if (hasTop) {
            g.text(font, top, x + 6, drawY, Theme.withAlpha(Theme.TEXT_PRIMARY, alpha), hideBg);
            drawY += 10;
        }
        if (hasPos) {
            g.text(font, pos, x + 6, drawY, Theme.withAlpha(Theme.TEXT_SECONDARY, alpha), hideBg);
            drawY += 10;
        }
        if (hasBiome) {
            g.text(font, biome, x + 6, drawY, Theme.withAlpha(Theme.TEXT_SECONDARY, alpha), hideBg);
        }
    }

    public void renderKeystrokes(GuiGraphicsExtractor g, Minecraft mc, int x, int y, float alpha, boolean editorPreview) {
        DeostoneModule mod = registry.get(ModuleRegistry.KEYSTROKES);
        ProfileConfig.ModuleState state = mod != null ? mod.state() : null;
        keystrokesOverlay.render(g, mc, registry.config(), state, x, y, alpha, editorPreview, false);
    }

    public void renderKeystrokesPreview(
            GuiGraphicsExtractor g,
            Minecraft mc,
            int x,
            int y,
            ProfileConfig.ModuleState state
    ) {
        previewKeystrokesOverlay.render(g, mc, registry.config(), state, x, y, 1.0f, false, true);
    }

    public void renderArmorStatus(GuiGraphicsExtractor g, Minecraft mc, int x, int y, float alpha, boolean editorPreview) {
        DeostoneModule mod = registry.get(ModuleRegistry.ARMOR_STATUS);
        ProfileConfig.ModuleState state = mod != null ? mod.state() : null;
        armorStatusOverlay.render(g, mc.font, state, x, y, alpha, editorPreview, false);
    }

    public void renderArmorStatusPreview(
            GuiGraphicsExtractor g,
            Font font,
            int boxX,
            int boxY,
            int boxW,
            int boxH,
            ProfileConfig.ModuleState state
    ) {
        armorStatusOverlay.renderPreviewInBox(g, font, boxX, boxY, boxW, boxH, state);
    }

    public void renderPotionStatus(GuiGraphicsExtractor g, Minecraft mc, int x, int y, float alpha, boolean editorPreview) {
        DeostoneModule mod = registry.get(ModuleRegistry.POTION_STATUS);
        ProfileConfig.ModuleState state = mod != null ? mod.state() : null;
        potionStatusOverlay.render(g, mc.font, state, x, y, alpha, editorPreview, false);
    }

    public void renderPotionStatusPreview(
            GuiGraphicsExtractor g,
            Font font,
            int boxX,
            int boxY,
            int boxW,
            int boxH,
            ProfileConfig.ModuleState state
    ) {
        potionStatusOverlay.renderPreviewInBox(g, font, boxX, boxY, boxW, boxH, state);
    }

    public void renderCombatStatus(GuiGraphicsExtractor g, Minecraft mc, int x, int y, float alpha, boolean editorPreview) {
        LocalPlayer player = mc.player;
        Font font = mc.font;

        int armorCount = 0;
        if (player != null) {
            for (EquipmentSlot slot : ARMOR_SLOTS) {
                if (!player.getItemBySlot(slot).isEmpty()) {
                    armorCount++;
                }
            }
        }
        Collection<MobEffectInstance> effects = player != null ? player.getActiveEffects() : java.util.List.of();

        if (!editorPreview && armorCount == 0 && effects.isEmpty()) {
            return;
        }

        boolean showSampleArmor = editorPreview && armorCount == 0;
        boolean showSampleEffects = editorPreview && effects.isEmpty();
        int shownArmor = showSampleArmor ? getSampleArmor().length : armorCount;
        int effectLines = showSampleEffects ? SAMPLE_POTIONS.length : Math.min(3, effects.size());

        int armorRowW = shownArmor > 0 ? shownArmor * 24 + 8 : 0;
        int rowW = Math.max(108, armorRowW);
        int armorH = shownArmor > 0 ? 27 : 4;
        int h = Math.max(22, armorH + effectLines * 16 + (effectLines > 0 ? 3 : 0));
        lastCombatWidth = rowW;
        lastCombatHeight = h;

        Theme.drawBorderedRect(
                g,
                x,
                y,
                rowW,
                h,
                Theme.withAlpha(Theme.HUD_BG, alpha),
                Theme.withAlpha(Theme.BORDER, alpha)
        );

        int ix = x + 5;
        if (player != null && armorCount > 0) {
            for (EquipmentSlot slot : ARMOR_SLOTS) {
                ItemStack stack = player.getItemBySlot(slot);
                if (stack.isEmpty()) {
                    continue;
                }
                g.item(stack, ix, y + 2);
                if (stack.isDamageableItem() && stack.getMaxDamage() > 0) {
                    int rem = Math.max(0, stack.getMaxDamage() - stack.getDamageValue());
                    int pct = Math.max(0, Math.min(100, Math.round((rem * 100.0f) / stack.getMaxDamage())));
                    combatBuf.setLength(0);
                    combatBuf.append(pct).append('%');
                    int col = pct <= 25 ? Theme.ACCENT : Theme.TEXT_PRIMARY;
                    g.text(font, combatBuf.toString(), ix + 1, y + 17, Theme.withAlpha(col, alpha), true);
                }
                ix += 24;
            }
        } else if (showSampleArmor) {
            ItemStack[] sampleArmorItems = getSampleArmor();
            for (int i = 0; i < sampleArmorItems.length; i++) {
                g.item(sampleArmorItems[i], ix, y + 2);
                combatBuf.setLength(0);
                combatBuf.append(SAMPLE_DURABILITY_PCT[i]).append('%');
                g.text(font, combatBuf.toString(), ix + 1, y + 17, Theme.withAlpha(Theme.TEXT_PRIMARY, alpha), true);
                ix += 24;
            }
        }

        int ey = y + armorH;
        if (showSampleEffects) {
            for (String sample : SAMPLE_POTIONS) {
                g.item(getPotionIcon(), x + 5, ey);
                g.text(font, sample, x + 23, ey + 4, Theme.withAlpha(Theme.TEXT_PRIMARY, alpha), false);
                ey += 16;
            }
        } else {
            int shown = 0;
            for (MobEffectInstance inst : effects) {
                if (shown >= 3) {
                    break;
                }
                int secs = Math.max(0, inst.getDuration() / 20);
                int mins = secs / 60;
                int remS = secs % 60;
                combatBuf.setLength(0);
                String effName = inst.getEffect().value().getDisplayName().getString();
                if (effName.length() > 11) {
                    combatBuf.append(effName, 0, 11);
                } else {
                    combatBuf.append(effName);
                }
                combatBuf.append(' ').append(mins).append(':');
                if (remS < 10) {
                    combatBuf.append('0');
                }
                combatBuf.append(remS);
                g.item(getPotionIcon(), x + 5, ey);
                g.text(font, combatBuf.toString(), x + 23, ey + 4, Theme.withAlpha(Theme.TEXT_PRIMARY, alpha), false);
                ey += 16;
                shown++;
            }
        }
    }

    public void renderTotemCounter(GuiGraphicsExtractor g, Minecraft mc, int x, int y, float alpha, boolean editorPreview) {
        LocalPlayer player = mc.player;
        Font font = mc.font;

        int count = 0;
        if (player != null) {
            Inventory inv = player.getInventory();
            int size = inv.getContainerSize();
            for (int i = 0; i < size; i++) {
                ItemStack stack = inv.getItem(i);
                if (!stack.isEmpty() && stack.is(Items.TOTEM_OF_UNDYING)) {
                    count += stack.getCount();
                }
            }
        }
        if (editorPreview && count == 0) {
            count = 4;
        }

        DeostoneModule mod = registry.get(ModuleRegistry.TOTEM_COUNTER);
        boolean popAlertEnabled = mod == null || mod.state().totemPopAlert;
        boolean recentlyPopped = !editorPreview && popAlertEnabled
                && (System.currentTimeMillis() - registry.lastTotemPopMs() < 1500L);

        int w = recentlyPopped ? 72 : TOTEM_WIDTH;
        int h = TOTEM_HEIGHT;

        Theme.drawBorderedRect(
                g,
                x,
                y,
                w,
                h,
                Theme.withAlpha(Theme.HUD_BG, alpha),
                Theme.withAlpha(recentlyPopped ? Theme.ACCENT : Theme.BORDER, alpha)
        );

        g.item(getTotemIcon(), x + 4, y + 2);
        int countColor = count <= 1 ? Theme.ACCENT : Theme.TEXT_PRIMARY;
        combatBuf.setLength(0);
        combatBuf.append('x').append(count);
        g.text(font, combatBuf.toString(), x + 23, y + 6, Theme.withAlpha(countColor, alpha), true);

        if (recentlyPopped) {
            g.text(font, "POP", x + 46, y + 6, Theme.withAlpha(Theme.ACCENT, alpha), true);
        }
    }

    public int widthFor(String id) {
        return switch (id) {
            case ModuleRegistry.HUD_TELEMETRY -> lastTelemetryWidth;
            case ModuleRegistry.ARMOR_STATUS -> armorStatusOverlay.lastWidth();
            case ModuleRegistry.POTION_STATUS -> potionStatusOverlay.lastWidth();
            case ModuleRegistry.KEYSTROKES -> KeystrokesOverlay.WIDTH;
            case ModuleRegistry.TOTEM_COUNTER -> TOTEM_WIDTH;
            default -> lastCombatWidth;
        };
    }

    public int heightFor(String id) {
        return switch (id) {
            case ModuleRegistry.HUD_TELEMETRY -> lastTelemetryHeight;
            case ModuleRegistry.ARMOR_STATUS -> armorStatusOverlay.lastHeight();
            case ModuleRegistry.POTION_STATUS -> potionStatusOverlay.lastHeight();
            case ModuleRegistry.KEYSTROKES -> {
                DeostoneModule mod = registry.get(ModuleRegistry.KEYSTROKES);
                yield KeystrokesOverlay.heightFor(mod != null ? mod.state() : null);
            }
            case ModuleRegistry.TOTEM_COUNTER -> TOTEM_HEIGHT;
            default -> lastCombatHeight;
        };
    }
}
