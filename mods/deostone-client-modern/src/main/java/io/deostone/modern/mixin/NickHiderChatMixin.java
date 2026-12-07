package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.components.ChatComponent;
import net.minecraft.network.chat.Component;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.ModifyVariable;

@Mixin(ChatComponent.class)
public abstract class NickHiderChatMixin {
    @Shadow
    @Final
    private Minecraft minecraft;

    @ModifyVariable(method = "addServerSystemMessage", at = @At("HEAD"), argsOnly = true)
    private Component deostone$maskServerSystemChat(Component message) {
        return deostone$mask(message);
    }

    @ModifyVariable(method = "addPlayerMessage", at = @At("HEAD"), argsOnly = true)
    private Component deostone$maskPlayerChat(Component message) {
        return deostone$mask(message);
    }

    private Component deostone$mask(Component message) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null || minecraft.getUser() == null) {
            return message;
        }
        return registry.maskUsername(message, minecraft.getUser().getName());
    }
}
