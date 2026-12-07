package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import io.deostone.client.modules.UhcItemScaler;
import net.minecraft.client.render.entity.ItemEntityRenderer;
import net.minecraft.client.render.platform.GlStateManager;
import net.minecraft.entity.ItemEntity;
import net.minecraft.item.ItemStack;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ItemEntityRenderer.class)
public abstract class MixinItemEntityRenderer {
    @Inject(
            method = "render(Lnet/minecraft/entity/ItemEntity;DDDFF)V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/client/render/entity/ItemEntityRenderer;applyItemBobbing(Lnet/minecraft/entity/ItemEntity;DDDFLnet/minecraft/client/render/model/block/BakedModel;)I",
                    shift = At.Shift.AFTER
            )
    )
    private void deostone$scaleUhcItem(ItemEntity entity, double x, double y, double z, float yaw, float tickDelta, CallbackInfo ci) {
        if (UhcItemScaler.shouldScale(entity)) {
            float scale = UhcItemScaler.scaleFactor();
            GlStateManager.scalef(scale, scale, scale);
        }
    }

    @Inject(method = "scaledStackSize(Lnet/minecraft/item/ItemStack;)I", at = @At("HEAD"), cancellable = true)
    private void deostone$unstackedGroundItems(ItemStack stack, CallbackInfoReturnable<Integer> cir) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (profile.entityDetailLimits && profile.unstackedGroundItems) {
            cir.setReturnValue(1);
        }
    }
}
