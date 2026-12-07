package io.deostone.modern.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.renderer.GameRenderer;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(GameRenderer.class)
public abstract class ReducedHurtCamMixin {
    @Inject(method = "bobHurt", at = @At("HEAD"), cancellable = true)
    private void deostone$reduceHurtCam(
            CameraRenderState cameraRenderState,
            PoseStack poseStack,
            CallbackInfo ci
    ) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry != null && registry.isEnabled(ModuleRegistry.PVP_VISUALS)) {
            DeostoneModule mod = registry.get(ModuleRegistry.PVP_VISUALS);
            if (mod != null && mod.state().reducedHurtCam) {
                ci.cancel();
            }
        }
    }
}
