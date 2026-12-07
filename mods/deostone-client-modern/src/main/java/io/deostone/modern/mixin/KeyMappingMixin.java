package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.Minecraft;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(KeyMapping.class)
public final class KeyMappingMixin {
    @Inject(method = "isDown", at = @At("RETURN"), cancellable = true)
    private void deostone$keepToggleSneakDown(CallbackInfoReturnable<Boolean> cir) {
        Minecraft mc = Minecraft.getInstance();
        if (mc == null || mc.options == null || mc.gui == null || mc.gui.screen() != null) {
            return;
        }
        if ((Object) this != mc.options.keyShift) {
            return;
        }
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null) {
            return;
        }
        DeostoneModule sprintMod = registry.get(ModuleRegistry.TOGGLE_SPRINT);
        if (sprintMod != null
                && registry.isEnabled(ModuleRegistry.TOGGLE_SPRINT)
                && sprintMod.state().toggleSneak
                && registry.isSneakToggled()) {
            cir.setReturnValue(true);
        }
    }
}
