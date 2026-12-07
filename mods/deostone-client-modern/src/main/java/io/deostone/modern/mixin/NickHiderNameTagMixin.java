package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.entity.EntityRenderer;
import net.minecraft.network.chat.Component;
import net.minecraft.world.entity.Entity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(EntityRenderer.class)
public abstract class NickHiderNameTagMixin<T extends Entity> {
    @Inject(method = "getNameTag", at = @At("RETURN"), cancellable = true)
    private void deostone$maskOwnNameTag(T entity, CallbackInfoReturnable<Component> cir) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        Minecraft mc = Minecraft.getInstance();
        if (registry == null || mc.player == null || entity != mc.player || mc.getUser() == null) {
            return;
        }
        Component current = cir.getReturnValue();
        if (current != null) {
            Component masked = registry.maskUsername(current, mc.getUser().getName());
            if (masked != current) {
                cir.setReturnValue(masked);
            }
        }
    }
}
