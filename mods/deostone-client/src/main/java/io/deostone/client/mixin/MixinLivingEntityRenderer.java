package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import io.deostone.client.modules.ClientPresets;
import net.minecraft.client.Minecraft;
import net.minecraft.client.render.entity.LivingEntityRenderer;
import net.minecraft.entity.living.LivingEntity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

import java.nio.FloatBuffer;

@Mixin(LivingEntityRenderer.class)
public abstract class MixinLivingEntityRenderer<T extends LivingEntity> {
    @Shadow
    protected FloatBuffer tintBuffer;

    @Inject(
            method = "setupOverlayColor(Lnet/minecraft/entity/living/LivingEntity;FZ)Z",
            at = @At(
                    value = "INVOKE",
                    target = "Ljava/nio/FloatBuffer;flip()Ljava/nio/Buffer;",
                    shift = At.Shift.BEFORE
            )
    )
    private void deostone$customHitTint(T entity, float tickDelta, boolean combine, CallbackInfoReturnable<Boolean> cir) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (profile.hitboxesAndTint && (entity.damagedTimer > 0 || entity.deathTicks > 0)) {
            float[] rgba = ClientPresets.parseHitTintRgbaFloat(profile.hitTintColor);
            this.tintBuffer.put(0, rgba[0]);
            this.tintBuffer.put(1, rgba[1]);
            this.tintBuffer.put(2, rgba[2]);
            this.tintBuffer.put(3, rgba[3]);
        }
    }

    @Inject(method = "shouldRenderNameTag(Lnet/minecraft/entity/living/LivingEntity;)Z", at = @At("RETURN"), cancellable = true)
    private void deostone$showOwnNametagInF5(T entity, CallbackInfoReturnable<Boolean> cir) {
        if (cir.getReturnValueZ()) {
            return;
        }
        ProfileConfig profile = DeostoneClientMod.profile();
        if (!profile.hudVanillaCleanup || !profile.showOwnNametagInF5) {
            return;
        }
        Minecraft mc = Minecraft.getInstance();
        if (entity == mc.player
                && mc.options != null
                && mc.options.perspective != 0
                && Minecraft.isDisplayGui()
                && !entity.isInvisibleTo(mc.player)
                && entity.rider == null) {
            cir.setReturnValue(true);
        }
    }
}
