package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import net.minecraft.client.Minecraft;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

/**
 * Reloads only LanguageManager when switching languages instead of refreshing all resources.
 * Automatically yields in DeostoneMixinPlugin when Sarcio is loaded.
 */
@Mixin(targets = "net.minecraft.client.gui.screen.menu.options.LanguageOptionsScreen$LanguageSelectionListWidget")
public abstract class MixinLanguageSelectionListWidget {
    @Redirect(
            method = "entryClicked(IZII)V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/client/Minecraft;reloadResources()V"
            ),
            require = 0
    )
    private void deostone$reloadLanguageOnly(Minecraft instance) {
        if (DeostoneClientMod.profile().fastReloads) {
            instance.getLanguageManager().reload(instance.getResourceManager());
        } else {
            instance.reloadResources();
        }
    }
}
