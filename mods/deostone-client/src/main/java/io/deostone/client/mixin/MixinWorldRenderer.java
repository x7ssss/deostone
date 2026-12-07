package io.deostone.client.mixin;

import io.deostone.client.modules.UhcItemScaler;
import net.minecraft.client.render.Culler;
import net.minecraft.client.render.world.WorldRenderer;
import net.minecraft.entity.Entity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(WorldRenderer.class)
public abstract class MixinWorldRenderer {
    @Inject(
            method = "renderEntities(Lnet/minecraft/entity/Entity;Lnet/minecraft/client/render/Culler;F)V",
            at = @At("HEAD")
    )
    private void deostone$enterEntityRender(Entity camera, Culler culler, float tickDelta, CallbackInfo ci) {
        UhcItemScaler.enterRenderEntities();
    }

    @Inject(
            method = "renderEntities(Lnet/minecraft/entity/Entity;Lnet/minecraft/client/render/Culler;F)V",
            at = @At("RETURN")
    )
    private void deostone$exitEntityRender(Entity camera, Culler culler, float tickDelta, CallbackInfo ci) {
        UhcItemScaler.exitRenderEntities();
    }
}
