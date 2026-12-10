package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import io.deostone.modern.qol.ChatQolAccess;
import net.minecraft.ChatFormatting;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.components.ChatComponent;
import net.minecraft.client.multiplayer.chat.GuiMessage;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.MutableComponent;
import net.minecraft.util.Mth;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Constant;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.ModifyConstant;
import org.spongepowered.asm.mixin.injection.ModifyVariable;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

import java.time.LocalTime;
import java.time.format.DateTimeFormatter;
import java.util.List;
import java.util.Locale;

@Mixin(ChatComponent.class)
public abstract class ChatQolComponentMixin implements ChatQolAccess {
    @Unique
    private static final int EXTENDED_CHAT_HISTORY = 4096;
    @Unique
    private static final DateTimeFormatter FMT_24H = DateTimeFormatter.ofPattern("HH:mm", Locale.ROOT);
    @Unique
    private static final DateTimeFormatter FMT_12H = DateTimeFormatter.ofPattern("h:mm a", Locale.ROOT);

    @Shadow
    @Final
    private Minecraft minecraft;

    @Shadow
    @Final
    private List<GuiMessage> allMessages;

    @Shadow
    @Final
    private List<GuiMessage.Line> trimmedMessages;

    @Shadow
    private int chatScrollbarPos;

    @Shadow
    private double getScale() {
        throw new AssertionError();
    }

    @Shadow
    private int getWidth() {
        throw new AssertionError();
    }

    @Shadow
    private int getLineHeight() {
        throw new AssertionError();
    }

    @Shadow
    public int getLinesPerPage() {
        throw new AssertionError();
    }

    @Unique
    private String deostone$lastRawMessage = null;

    @Unique
    private GuiMessage deostone$lastGuiMessage = null;

    @Unique
    private int deostone$duplicateCount = 1;

    @ModifyConstant(
            method = {"addMessageToQueue", "addMessageToDisplayQueue"},
            constant = @Constant(intValue = 100)
    )
    private int deostone$extendChatHistory(int original) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry != null && registry.isEnabled(ModuleRegistry.CHAT_QOL)) {
            DeostoneModule mod = registry.get(ModuleRegistry.CHAT_QOL);
            if (mod != null && mod.state().chatExtendedHistory) {
                return EXTENDED_CHAT_HISTORY;
            }
        }
        return original;
    }

    @ModifyVariable(method = "addMessage", at = @At("HEAD"), argsOnly = true, ordinal = 0)
    private Component deostone$enhanceChatMessage(Component message) {
        if (message == null) {
            return null;
        }
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null || !registry.isEnabled(ModuleRegistry.CHAT_QOL)) {
            deostone$lastRawMessage = null;
            deostone$lastGuiMessage = null;
            deostone$duplicateCount = 1;
            return message;
        }
        DeostoneModule mod = registry.get(ModuleRegistry.CHAT_QOL);
        if (mod == null) {
            return message;
        }

        String rawText = message.getString();
        Component working = message;

        if (mod.state().chatStackDuplicates
                && !rawText.isEmpty()
                && rawText.equals(deostone$lastRawMessage)
                && deostone$lastGuiMessage != null
                && !allMessages.isEmpty()
                && allMessages.getFirst() == deostone$lastGuiMessage) {
            deostone$duplicateCount++;
            GuiMessage prev = deostone$lastGuiMessage;
            allMessages.removeFirst();
            while (!trimmedMessages.isEmpty() && trimmedMessages.getFirst().parent() == prev) {
                trimmedMessages.removeFirst();
            }
            MutableComponent stacked = message.copy();
            stacked.append(Component.literal(" (x" + deostone$duplicateCount + ")").withStyle(ChatFormatting.GRAY));
            working = stacked;
        } else {
            deostone$lastRawMessage = rawText;
            deostone$duplicateCount = 1;
        }

        if (mod.state().chatTimestamps) {
            boolean use12h = "12h".equalsIgnoreCase(mod.state().chatTimestampFormat);
            String stamp = LocalTime.now().format(use12h ? FMT_12H : FMT_24H);
            working = Component.literal("[" + stamp + "] ")
                    .withStyle(ChatFormatting.DARK_GRAY)
                    .append(working);
        }

        return working;
    }

    @Inject(method = "addMessageToQueue", at = @At("HEAD"))
    private void deostone$trackLatestMessage(GuiMessage message, CallbackInfo ci) {
        deostone$lastGuiMessage = message;
    }

    @Inject(method = "clearMessages", at = @At("HEAD"))
    private void deostone$resetDuplicateState(boolean clearSentHistory, CallbackInfo ci) {
        deostone$lastRawMessage = null;
        deostone$lastGuiMessage = null;
        deostone$duplicateCount = 1;
    }

    @Override
    public String deostone$getMessageAt(double mouseX, double mouseY) {
        if (trimmedMessages.isEmpty() || minecraft.getWindow() == null) {
            return null;
        }
        double scale = getScale();
        if (scale <= 0.0) {
            return null;
        }
        int chatWidth = Mth.ceil((float) getWidth() / (float) scale);
        double chatX = (mouseX - 4.0) / scale;
        if (chatX < -2.0 || chatX > chatWidth + 4.0) {
            return null;
        }

        int guiHeight = minecraft.getWindow().getGuiScaledHeight();
        int bottomY = Mth.floor((float) (guiHeight - 40) / (float) scale);
        int lineHeight = getLineHeight();
        if (lineHeight <= 0) {
            return null;
        }

        double chatY = mouseY / scale;
        int lineOffset = Mth.floor((bottomY - chatY) / (double) lineHeight);
        if (lineOffset < 0 || lineOffset >= getLinesPerPage()) {
            return null;
        }

        int index = lineOffset + chatScrollbarPos;
        if (index < 0 || index >= trimmedMessages.size()) {
            return null;
        }
        GuiMessage.Line line = trimmedMessages.get(index);
        return line.parent().content().getString();
    }
}
