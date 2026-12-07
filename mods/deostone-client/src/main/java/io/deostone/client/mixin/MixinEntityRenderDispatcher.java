package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import io.deostone.client.modules.ClientPresets;
import net.minecraft.client.render.entity.EntityRenderDispatcher;
import net.minecraft.client.render.platform.GlStateManager;
import net.minecraft.client.render.vertex.BufferBuilder;
import net.minecraft.client.render.world.WorldRenderer;
import net.minecraft.entity.Entity;
import net.minecraft.util.math.Box;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(EntityRenderDispatcher.class)
public abstract class MixinEntityRenderDispatcher {
    @Redirect(
            method = "renderHitbox(Lnet/minecraft/entity/Entity;DDDFF)V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/client/render/world/WorldRenderer;renderOutlineShape(Lnet/minecraft/util/math/Box;IIII)V",
                    ordinal = 0
            )
    )
    private void deostone$customHitboxOutline(Box box, int r, int g, int b, int a) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (profile.hitboxesAndTint) {
            int[] rgba = ClientPresets.parseHitboxRgbaInt(profile.hitboxColor);
            if (rgba[3] < 255) {
                GlStateManager.enableBlend();
                GlStateManager.blendFuncSeparate(770, 771, 1, 0);
            }
            WorldRenderer.renderOutlineShape(box, rgba[0], rgba[1], rgba[2], rgba[3]);
            return;
        }
        WorldRenderer.renderOutlineShape(box, r, g, b, a);
    }

    @Redirect(
            method = "renderHitbox(Lnet/minecraft/entity/Entity;DDDFF)V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/client/render/world/WorldRenderer;renderOutlineShape(Lnet/minecraft/util/math/Box;IIII)V",
                    ordinal = 1
            )
    )
    private void deostone$hideEyeHeightBox(Box box, int r, int g, int b, int a) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (profile.hitboxesAndTint && profile.hideEyeLine) {
            return;
        }
        WorldRenderer.renderOutlineShape(box, r, g, b, a);
    }

    @Redirect(
            method = "renderHitbox(Lnet/minecraft/entity/Entity;DDDFF)V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/client/render/vertex/BufferBuilder;color(IIII)Lnet/minecraft/client/render/vertex/BufferBuilder;"
            )
    )
    private BufferBuilder deostone$hideBlueLookLine(BufferBuilder builder, int r, int g, int b, int a) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (profile.hitboxesAndTint && profile.hideEyeLine) {
            GlStateManager.enableBlend();
            GlStateManager.blendFuncSeparate(770, 771, 1, 0);
            return builder.color(0, 0, 0, 0);
        }
        return builder.color(r, g, b, a);
    }

    @Inject(method = "renderHitbox(Lnet/minecraft/entity/Entity;DDDFF)V", at = @At("RETURN"))
    private void deostone$restoreHitboxBlend(Entity entity, double x, double y, double z, float yaw, float tickDelta, CallbackInfo ci) {
        if (DeostoneClientMod.profile().hitboxesAndTint) {
            GlStateManager.disableBlend();
        }
    }
}
