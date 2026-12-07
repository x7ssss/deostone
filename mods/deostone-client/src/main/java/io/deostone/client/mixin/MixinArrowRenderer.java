package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import net.minecraft.client.render.entity.ArrowRenderer;
import net.minecraft.entity.projectile.ArrowEntity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ArrowRenderer.class)
public abstract class MixinArrowRenderer {
    @Inject(
            method = "render(Lnet/minecraft/entity/projectile/ArrowEntity;DDDFF)V",
            at = @At("HEAD"),
            cancellable = true
    )
    private void deostone$hideGroundedArrows(ArrowEntity entity, double x, double y, double z, float yaw, float tickDelta, CallbackInfo ci) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (profile.entityDetailLimits
                && profile.hideGroundedArrows
                && ((ArrowEntityAccessor) (Object) entity).deostone$isInGround()) {
            ci.cancel();
        }
    }
}
