package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import net.minecraft.client.Minecraft;
import net.minecraft.client.render.ItemInHandRenderer;
import net.minecraft.client.render.platform.GlStateManager;
import net.minecraft.entity.living.effect.StatusEffect;
import net.minecraft.item.ItemStack;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ItemInHandRenderer.class)
public abstract class MixinItemInHandRenderer {
    @Shadow
    @Final
    private Minecraft minecraft;

    @Shadow
    private ItemStack itemInHand;

    @Shadow
    private int selectedSlot;

    @Shadow
    protected abstract void applyFirstPersonTransform(float equipProgress, float swingProgress);

    @Unique
    private boolean deostone$pushedFireMatrix = false;

    @Unique
    private float deostone$capturedSwingProgress = 0.0f;

    @Inject(method = "renderOnFireEffect(F)V", at = @At("HEAD"), cancellable = true)
    private void deostone$lowFireHead(float tickDelta, CallbackInfo ci) {
        if (!DeostoneClientMod.profile().clearVisuals || !DeostoneClientMod.profile().clearVisualsLowFire) {
            return;
        }
        if (this.minecraft.player != null && this.minecraft.player.hasStatusEffect(StatusEffect.FIRE_RESISTANCE)) {
            ci.cancel();
            return;
        }
        GlStateManager.pushMatrix();
        GlStateManager.translatef(0.0f, -0.27f, 0.0f);
        this.deostone$pushedFireMatrix = true;
    }

    @Inject(method = "renderOnFireEffect(F)V", at = @At("RETURN"))
    private void deostone$lowFireReturn(float tickDelta, CallbackInfo ci) {
        if (this.deostone$pushedFireMatrix) {
            this.deostone$pushedFireMatrix = false;
            GlStateManager.popMatrix();
        }
    }

    @Inject(method = "renderInWaterEffect(F)V", at = @At("HEAD"), cancellable = true)
    private void deostone$clearWater(float tickDelta, CallbackInfo ci) {
        if (DeostoneClientMod.profile().clearVisuals && DeostoneClientMod.profile().clearVisualsClearWater) {
            ci.cancel();
        }
    }

    @Inject(method = "renderInFirstPerson(F)V", at = @At("HEAD"))
    private void deostone$captureSwingProgress(float tickDelta, CallbackInfo ci) {
        if (this.minecraft.player != null) {
            this.deostone$capturedSwingProgress = this.minecraft.player.getAttackAnimationProgress(tickDelta);
        } else {
            this.deostone$capturedSwingProgress = 0.0f;
        }
    }

    @Redirect(
            method = "renderInFirstPerson(F)V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/client/render/ItemInHandRenderer;applyFirstPersonTransform(FF)V"
            )
    )
    private void deostone$applyOldAnimationsSwing(ItemInHandRenderer self, float equipProgress, float swingProgress) {
        if (DeostoneClientMod.profile().oldAnimations && swingProgress == 0.0f && this.deostone$capturedSwingProgress > 0.0f) {
            this.applyFirstPersonTransform(equipProgress, this.deostone$capturedSwingProgress);
            return;
        }
        this.applyFirstPersonTransform(equipProgress, swingProgress);
    }

    @Inject(method = "onBlockUsed()V", at = @At("HEAD"), cancellable = true)
    private void deostone$cancelBlockUseEquipDip(CallbackInfo ci) {
        if (DeostoneClientMod.profile().oldAnimations) {
            ci.cancel();
        }
    }

    @Inject(method = "onItemUsed()V", at = @At("HEAD"), cancellable = true)
    private void deostone$cancelItemUseEquipDip(CallbackInfo ci) {
        if (DeostoneClientMod.profile().oldAnimations) {
            ci.cancel();
        }
    }

    @Redirect(
            method = "tick()V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/item/ItemStack;isEqualForHoldAnimation(Lnet/minecraft/item/ItemStack;)Z"
            )
    )
    private boolean deostone$preventNbtEquipReset(ItemStack previous, ItemStack current) {
        if (DeostoneClientMod.profile().oldAnimations
                && this.minecraft.player != null
                && this.minecraft.player.inventory != null
                && this.selectedSlot == this.minecraft.player.inventory.selectedSlot
                && previous != null
                && current != null
                && previous.getItem() == current.getItem()
                && previous.getMetadata() == current.getMetadata()) {
            return true;
        }
        return previous.isEqualForHoldAnimation(current);
    }
}
