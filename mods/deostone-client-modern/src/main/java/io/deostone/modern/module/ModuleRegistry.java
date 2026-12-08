package io.deostone.modern.module;

import io.deostone.modern.config.ProfileConfig;
import io.deostone.modern.policy.ServerPolicyGate;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.MutableComponent;
import net.minecraft.network.chat.contents.PlainTextContents;
import net.minecraft.network.chat.contents.TranslatableContents;

import java.lang.reflect.Method;
import java.util.Collection;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.Locale;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

public final class ModuleRegistry {
    public static final String HUD_TELEMETRY = "hud_telemetry";
    public static final String HUD_COMBAT_STATUS = "hud_combat_status";
    public static final String KEYSTROKES = "keystrokes";
    public static final String TOGGLE_SPRINT = "toggle_sprint";
    public static final String ZOOM = "zoom";
    public static final String FULLBRIGHT = "fullbright";
    public static final String CUSTOM_CROSSHAIR = "custom_crosshair";
    public static final String SNAPLOOK = "snaplook";
    public static final String NICK_HIDER = "nick_hider";
    public static final String PVP_VISUALS = "pvp_visuals";
    public static final String TOTEM_COUNTER = "totem_counter";
    public static final String SCREEN_CLARITY = "screen_clarity";
    public static final String TIME_CHANGER = "time_changer";

    private final ProfileConfig config;
    private final ServerPolicyGate policyGate = new ServerPolicyGate();
    private final Map<String, DeostoneModule> modules = new LinkedHashMap<>();

    // Runtime state for QoL modules
    private boolean sprintToggled = true;
    private boolean sneakToggled = false;
    private boolean zoomHeld = false;
    private double currentZoomMultiplier = 1.0;

    // Cached nick-hider pattern
    private String cachedRealName;
    private Pattern cachedNamePattern;

    // Cached Iris shader detection
    private long lastIrisCheckMs = 0L;
    private boolean irisShadersActive = false;
    private boolean irisReflectionFailed = false;
    private Method irisGetInstanceMethod;
    private Method irisIsPackInUseMethod;

    // Totem pop alert timestamp
    private volatile long lastTotemPopMs = 0L;

    public ModuleRegistry(ProfileConfig config) {
        this.config = config;
        register(
                HUD_TELEMETRY,
                "HUD Telemetry",
                "Zero-allocation FPS (4 Hz), ping, XYZ, and facing overlay.",
                Category.HUD,
                true,
                true,
                8,
                8
        );
        register(
                HUD_COMBAT_STATUS,
                "Combat Status",
                "Displays worn armor durability and active potion timers.",
                Category.PVP,
                true,
                false,
                8,
                44
        );
        register(
                KEYSTROKES,
                "Keystrokes",
                "Live WASD, LMB/RMB CPS, and Space keystroke overlay.",
                Category.PVP,
                true,
                false,
                8,
                88
        );
        register(
                TOGGLE_SPRINT,
                "Toggle Sprint",
                "Persistent sprint toggle with optional GUI-safe toggle sneak.",
                Category.PVP,
                false,
                true,
                0,
                0
        );
        register(
                ZOOM,
                "Zoom",
                "Hold C to zoom with scroll-wheel depth and smooth transition.",
                Category.QOL,
                false,
                true,
                0,
                0
        );
        register(
                FULLBRIGHT,
                "Fullbright",
                "Client-side brightness boost (auto-pauses when Iris shaders are active).",
                Category.QOL,
                false,
                true,
                0,
                0
        );
        register(
                CUSTOM_CROSSHAIR,
                "Custom Crosshair",
                "Crisp geometric crosshair via GuiGraphics (Cross, Dot, Cross+Dot).",
                Category.PVP,
                false,
                false,
                0,
                0
        );
        register(
                SNAPLOOK,
                "SnapLook",
                "Hold V (configurable) for instant third-person rear view; snaps back on release.",
                Category.QOL,
                false,
                true,
                0,
                0
        );
        register(
                NICK_HIDER,
                "Nick Hider",
                "Client-side alias masking your username in chat, tablist, and own nametag.",
                Category.PVP,
                false,
                false,
                0,
                0
        );
        register(
                PVP_VISUALS,
                "PvP Visuals",
                "Low fire overlay and reduced hurt camera shake for PvP and UHC.",
                Category.PVP,
                false,
                true,
                0,
                0
        );
        register(
                TOTEM_COUNTER,
                "Totem Counter",
                "HUD Totem of Undying counter with low-count warning and pop alert.",
                Category.PVP,
                true,
                false,
                8,
                156
        );
        register(
                SCREEN_CLARITY,
                "Screen Clarity",
                "Removes carved pumpkin blur and optional screen-edge vignette.",
                Category.QOL,
                false,
                true,
                0,
                0
        );
        register(
                TIME_CHANGER,
                "Time & Weather",
                "Client-side visual time of day and weather presets.",
                Category.QOL,
                false,
                false,
                0,
                0
        );
    }

    private void register(
            String id,
            String name,
            String description,
            Category category,
            boolean hudElement,
            boolean defaultEnabled,
            int defaultX,
            int defaultY
    ) {
        ProfileConfig.ModuleState state = config.getOrCreate(id, defaultEnabled, defaultX, defaultY);
        modules.put(id, new DeostoneModule(id, name, description, category, hudElement, state));
    }

    public ProfileConfig config() {
        return config;
    }

    public ServerPolicyGate policyGate() {
        return policyGate;
    }

    public Collection<DeostoneModule> all() {
        return Collections.unmodifiableCollection(modules.values());
    }

    public DeostoneModule get(String id) {
        return modules.get(id);
    }

    public boolean isEnabled(String id) {
        if (policyGate.isModuleRestricted(id)) {
            return false;
        }
        DeostoneModule mod = modules.get(id);
        return mod != null && mod.isEnabled();
    }

    public boolean isSprintToggled() {
        return sprintToggled;
    }

    public void toggleSprint() {
        sprintToggled = !sprintToggled;
    }

    public boolean isSneakToggled() {
        return sneakToggled;
    }

    public void toggleSneak() {
        sneakToggled = !sneakToggled;
    }

    public void setSneakToggled(boolean toggled) {
        sneakToggled = toggled;
    }

    public void notifyTotemPop() {
        lastTotemPopMs = System.currentTimeMillis();
    }

    public long lastTotemPopMs() {
        return lastTotemPopMs;
    }

    public long resolveTimeOverrideTicks() {
        if (!isEnabled(TIME_CHANGER)) {
            return -1L;
        }
        DeostoneModule mod = get(TIME_CHANGER);
        String preset = mod != null && mod.state().timePreset != null ? mod.state().timePreset : "Server";
        return switch (preset) {
            case "Day" -> 1000L;
            case "Noon" -> 6000L;
            case "Sunset" -> 12500L;
            case "Midnight" -> 18000L;
            default -> -1L;
        };
    }

    public float resolveRainOverride() {
        if (!isEnabled(TIME_CHANGER)) {
            return -1.0f;
        }
        DeostoneModule mod = get(TIME_CHANGER);
        String preset = mod != null && mod.state().weatherPreset != null ? mod.state().weatherPreset : "Server";
        return switch (preset) {
            case "Clear" -> 0.0f;
            case "Rain" -> 1.0f;
            default -> -1.0f;
        };
    }

    public boolean isZoomHeld() {
        return zoomHeld && isEnabled(ZOOM);
    }

    public void setZoomHeld(boolean held) {
        this.zoomHeld = held;
    }

    public void adjustZoomScroll(double verticalDelta) {
        DeostoneModule zoom = get(ZOOM);
        if (zoom == null) {
            return;
        }
        double factor = zoom.state().zoomFactor;
        if (verticalDelta > 0) {
            factor *= 0.85;
        } else if (verticalDelta < 0) {
            factor /= 0.85;
        }
        zoom.state().zoomFactor = Math.max(0.05, Math.min(0.75, factor));
    }

    public double stepZoomMultiplier(double dtSeconds) {
        DeostoneModule zoom = get(ZOOM);
        double target = isZoomHeld() && zoom != null ? zoom.state().zoomFactor : 1.0;
        boolean smooth = zoom == null || zoom.state().smoothZoom;
        if (!smooth) {
            currentZoomMultiplier = target;
            return currentZoomMultiplier;
        }
        double alpha = 1.0 - Math.exp(-16.0 * Math.max(0.0, Math.min(0.1, dtSeconds)));
        currentZoomMultiplier += (target - currentZoomMultiplier) * alpha;
        if (Math.abs(target - currentZoomMultiplier) < 0.001) {
            currentZoomMultiplier = target;
        }
        return currentZoomMultiplier;
    }

    public boolean isFullbrightActive() {
        return isEnabled(FULLBRIGHT) && !areIrisShadersActive();
    }

    public boolean areIrisShadersActive() {
        long now = System.currentTimeMillis();
        if (now - lastIrisCheckMs < 1500L) {
            return irisShadersActive;
        }
        lastIrisCheckMs = now;
        if (!FabricLoader.getInstance().isModLoaded("iris") || irisReflectionFailed) {
            irisShadersActive = false;
            return false;
        }
        try {
            if (irisGetInstanceMethod == null) {
                Class<?> api = Class.forName("net.irisshaders.iris.api.v0.IrisApi");
                irisGetInstanceMethod = api.getMethod("getInstance");
                irisIsPackInUseMethod = api.getMethod("isShaderPackInUse");
            }
            Object instance = irisGetInstanceMethod.invoke(null);
            Object active = irisIsPackInUseMethod.invoke(instance);
            irisShadersActive = Boolean.TRUE.equals(active);
        } catch (Throwable ignored) {
            irisReflectionFailed = true;
            irisShadersActive = false;
        }
        return irisShadersActive;
    }

    public Component maskUsername(Component input, String realName) {
        if (input == null || realName == null || realName.isEmpty() || !isEnabled(NICK_HIDER)) {
            return input;
        }
        String raw = input.getString();
        if (!raw.toLowerCase(Locale.ROOT).contains(realName.toLowerCase(Locale.ROOT))) {
            return input;
        }
        DeostoneModule mod = get(NICK_HIDER);
        String alias = (mod != null && mod.state().nickAlias != null && !mod.state().nickAlias.isBlank())
                ? mod.state().nickAlias.trim()
                : "Deostone";
        if (!realName.equals(cachedRealName) || cachedNamePattern == null) {
            cachedRealName = realName;
            cachedNamePattern = Pattern.compile(Pattern.quote(realName), Pattern.CASE_INSENSITIVE);
        }
        String quotedAlias = Matcher.quoteReplacement(alias);
        return rewriteComponent(input, cachedNamePattern, quotedAlias);
    }

    private static Component rewriteComponent(Component component, Pattern pattern, String quotedAlias) {
        MutableComponent out;
        if (component.getContents() instanceof PlainTextContents plain) {
            String replaced = pattern.matcher(plain.text()).replaceAll(quotedAlias);
            out = Component.literal(replaced);
        } else if (component.getContents() instanceof TranslatableContents tc) {
            Object[] origArgs = tc.getArgs();
            Object[] newArgs = new Object[origArgs.length];
            for (int i = 0; i < origArgs.length; i++) {
                Object arg = origArgs[i];
                if (arg instanceof Component c) {
                    newArgs[i] = rewriteComponent(c, pattern, quotedAlias);
                } else if (arg instanceof String s) {
                    newArgs[i] = pattern.matcher(s).replaceAll(quotedAlias);
                } else {
                    newArgs[i] = arg;
                }
            }
            out = Component.translatableWithFallback(tc.getKey(), tc.getFallback(), newArgs);
        } else {
            out = component.plainCopy();
        }
        out.setStyle(component.getStyle());
        for (Component sibling : component.getSiblings()) {
            out.append(rewriteComponent(sibling, pattern, quotedAlias));
        }
        return out;
    }
}
