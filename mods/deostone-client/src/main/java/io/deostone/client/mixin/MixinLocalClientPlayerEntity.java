package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import net.minecraft.client.entity.living.player.LocalClientPlayerEntity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(LocalClientPlayerEntity.class)
public abstract class MixinLocalClientPlayerEntity {
    @Inject(method = "tick()V", at = @At("HEAD"))
    private void deostone$tickSprint(CallbackInfo ci) {
        DeostoneClientMod.toggleSprint().tickPlayer((LocalClientPlayerEntity) (Object) this);
    }
}
