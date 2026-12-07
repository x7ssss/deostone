package io.deostone.client.modules;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.compliance.ServerComplianceEngine;
import io.deostone.client.config.ProfileConfig;
import net.minecraft.entity.ItemEntity;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;
import net.minecraft.item.Items;

/**
 * Compliance-gated dropped UHC item scaler (golden apples, skulls/heads, diamonds, gold ingots).
 */
public final class UhcItemScaler {
    private static int renderEntitiesDepth = 0;

    private UhcItemScaler() {
    }

    public static void enterRenderEntities() {
        renderEntitiesDepth++;
    }

    public static void exitRenderEntities() {
        if (renderEntitiesDepth > 0) {
            renderEntitiesDepth--;
        }
    }

    public static boolean isInRenderEntities() {
        return renderEntitiesDepth > 0;
    }

    public static boolean isEnabled() {
        ProfileConfig profile = DeostoneClientMod.profile();
        return profile.uhcItemScaler
                && !DeostoneClientMod.compliance().isModuleLocked(ServerComplianceEngine.MOD_UHC_ITEM_SCALER);
    }

    public static boolean shouldScale(ItemEntity entity) {
        if (entity == null || !isEnabled()) {
            return false;
        }
        ItemStack stack = entity.getItem();
        if (stack == null) {
            return false;
        }
        Item item = stack.getItem();
        return item == Items.GOLDEN_APPLE
                || item == Items.SKULL
                || item == Items.DIAMOND
                || item == Items.GOLD_INGOT;
    }

    public static float scaleFactor() {
        float raw = DeostoneClientMod.profile().uhcItemScale;
        if (raw < 1.5f) {
            return 1.5f;
        }
        if (raw > 2.0f) {
            return 2.0f;
        }
        return raw;
    }
}
