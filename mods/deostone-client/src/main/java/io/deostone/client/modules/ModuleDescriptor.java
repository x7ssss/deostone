package io.deostone.client.modules;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.compliance.ServerComplianceEngine;
import io.deostone.client.config.ProfileConfig;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.function.BiConsumer;
import java.util.function.Function;

public final class ModuleDescriptor {
    public final String id;
    public final String name;
    public final String description;
    public final ModuleCategory category;
    public final List<ModuleOption> options;
    private final Function<ProfileConfig, Boolean> getter;
    private final BiConsumer<ProfileConfig, Boolean> setter;

    public ModuleDescriptor(
            String id,
            String name,
            String description,
            ModuleCategory category,
            Function<ProfileConfig, Boolean> getter,
            BiConsumer<ProfileConfig, Boolean> setter,
            ModuleOption... options
    ) {
        this.id = id;
        this.name = name;
        this.description = description;
        this.category = category;
        this.getter = getter;
        this.setter = setter;
        this.options = options == null || options.length == 0
                ? Collections.emptyList()
                : Collections.unmodifiableList(Arrays.asList(options));
    }

    public boolean hasOptions() {
        return !options.isEmpty();
    }

    public boolean isEnabled(ProfileConfig profile) {
        return getter.apply(profile);
    }

    public boolean isLocked() {
        return DeostoneClientMod.compliance().isModuleLocked(id);
    }

    public void toggle(ProfileConfig profile) {
        if (isLocked()) {
            setter.accept(profile, false);
            return;
        }
        setter.accept(profile, !getter.apply(profile));
    }

    public static List<ModuleDescriptor> createRegistry() {
        List<ModuleDescriptor> list = new ArrayList<>();
        list.add(new ModuleDescriptor(
                "mouse_delay_fix",
                "Mouse Delay Fix",
                "Fixes slight 1.8 mouse look input lag",
                ModuleCategory.PERFORMANCE,
                p -> p.mouseDelayFix,
                (p, v) -> p.mouseDelayFix = v
        ));
        list.add(new ModuleDescriptor(
                "clear_visuals",
                "Clear Visuals",
                "Lowers fire overlay, clears water, and reduces damage shake",
                ModuleCategory.PERFORMANCE,
                p -> p.clearVisuals,
                (p, v) -> p.clearVisuals = v,
                ModuleOption.toggle(
                        "Low Fire",
                        "Lowers first-person fire and hides it with Fire Resistance",
                        p -> p.clearVisualsLowFire,
                        (p, v) -> p.clearVisualsLowFire = v
                ),
                ModuleOption.toggle(
                        "Clear Water",
                        "Removes the dark tint when looking underwater",
                        p -> p.clearVisualsClearWater,
                        (p, v) -> p.clearVisualsClearWater = v
                ),
                ModuleOption.toggle(
                        "Reduced Hurt Cam",
                        "Reduces screen shake when taking damage",
                        p -> p.clearVisualsReducedHurtCam,
                        (p, v) -> p.clearVisualsReducedHurtCam = v
                )
        ));
        list.add(new ModuleDescriptor(
                "fullbright",
                "Fullbright",
                "Brightens dark caves and smooths Night Vision fade",
                ModuleCategory.PERFORMANCE,
                p -> p.fullbright,
                (p, v) -> p.fullbright = v
        ));
        list.add(new ModuleDescriptor(
                "old_animations",
                "1.7 Old Animations",
                "Restores classic 1.7 sword block-hitting and item visuals",
                ModuleCategory.PVP_UHC,
                p -> p.oldAnimations,
                (p, v) -> p.oldAnimations = v
        ));
        list.add(new ModuleDescriptor(
                "chat_qol",
                "Chat QoL",
                "Combines repeated messages, expands history, keeps drafts",
                ModuleCategory.PERFORMANCE,
                p -> p.chatQol,
                (p, v) -> p.chatQol = v
        ));
        list.add(new ModuleDescriptor(
                "particle_controls",
                "Particle Controls",
                "Skips heavy particle collisions and caps max active particles",
                ModuleCategory.PERFORMANCE,
                p -> p.particleControls,
                (p, v) -> p.particleControls = v,
                ModuleOption.toggle(
                        "Skip Particle Physics",
                        "Skips per-tick block collision checks for decorative particles",
                        p -> p.disableParticlePhysics,
                        (p, v) -> p.disableParticlePhysics = v
                ),
                ModuleOption.cycle(
                        "Max Particles",
                        "Caps active particles per bucket to protect 1% low FPS",
                        p -> ClientPresets.particleLimitLabel(p.maxParticlesPreset),
                        p -> p.maxParticlesPreset = ClientPresets.nextParticleLimit(p.maxParticlesPreset)
                ),
                ModuleOption.toggle(
                        "Hide Block Break Debris",
                        "Hides block-breaking particles while mining",
                        p -> p.disableBlockBreakParticles,
                        (p, v) -> p.disableBlockBreakParticles = v
                )
        ));
        list.add(new ModuleDescriptor(
                "optimized_world_swap",
                "Optimized World Swap",
                "Removes unnecessary freezes when switching servers or lobbies",
                ModuleCategory.PERFORMANCE,
                p -> p.optimizedWorldSwap,
                (p, v) -> p.optimizedWorldSwap = v
        ));
        list.add(new ModuleDescriptor(
                "fast_reloads",
                "Fast Reloads",
                "Instant language switches and separate audio or texture reloads",
                ModuleCategory.PERFORMANCE,
                p -> p.fastReloads,
                (p, v) -> p.fastReloads = v
        ));
        list.add(new ModuleDescriptor(
                "entity_detail_limits",
                "Entity Detail Limits",
                "Caps tile entity render distance and trims clutter items or arrows",
                ModuleCategory.PERFORMANCE,
                p -> p.entityDetailLimits,
                (p, v) -> p.entityDetailLimits = v,
                ModuleOption.toggle(
                        "Hide Stuck Arrows",
                        "Stops rendering arrows already stuck in blocks",
                        p -> p.hideGroundedArrows,
                        (p, v) -> p.hideGroundedArrows = v
                ),
                ModuleOption.toggle(
                        "Single Ground Items",
                        "Renders dropped item stacks as a single item for faster frames",
                        p -> p.unstackedGroundItems,
                        (p, v) -> p.unstackedGroundItems = v
                ),
                ModuleOption.cycle(
                        "Tile Entity Range",
                        "Maximum render distance for chests, banners, and skulls",
                        p -> ClientPresets.tileEntityDistanceLabel(p.tileEntityMaxDistance),
                        p -> p.tileEntityMaxDistance = ClientPresets.nextTileEntityDistance(p.tileEntityMaxDistance)
                )
        ));
        list.add(new ModuleDescriptor(
                "toggle_sprint",
                "Toggle Sprint",
                "Stay sprinting automatically while moving forward",
                ModuleCategory.PVP_UHC,
                p -> p.toggleSprint,
                (p, v) -> p.toggleSprint = v
        ));
        list.add(new ModuleDescriptor(
                "toggle_sneak",
                "Toggle Sneak",
                "Tap sneak to stay crouched; pauses when menus open",
                ModuleCategory.PVP_UHC,
                p -> p.toggleSneak,
                (p, v) -> {
                    p.toggleSneak = v;
                    if (!v) {
                        DeostoneClientMod.toggleSprint().clearSneak();
                    }
                }
        ));
        list.add(new ModuleDescriptor(
                "zoom",
                "Zoom (C)",
                "Hold C to zoom in with scroll wheel control",
                ModuleCategory.PVP_UHC,
                p -> p.zoom,
                (p, v) -> {
                    p.zoom = v;
                    if (!v) {
                        DeostoneClientMod.zoom().reset();
                    }
                }
        ));
        list.add(new ModuleDescriptor(
                "snaplook",
                "Snaplook (V)",
                "Hold V for a quick rear-view camera peek",
                ModuleCategory.PVP_UHC,
                p -> p.snaplook,
                (p, v) -> p.snaplook = v
        ));
        list.add(new ModuleDescriptor(
                ServerComplianceEngine.MOD_FREELOOK,
                "Freelook (Left Alt)",
                "Look around freely while walking straight (off on strict servers)",
                ModuleCategory.PVP_UHC,
                p -> p.freelook,
                (p, v) -> {
                    p.freelook = v;
                    if (!v) {
                        DeostoneClientMod.perspective().forceDisableFreelook();
                    }
                }
        ));
        list.add(new ModuleDescriptor(
                ServerComplianceEngine.MOD_UHC_ITEM_SCALER,
                "UHC Item Scaler",
                "Makes golden apples, heads, and ores larger on the ground",
                ModuleCategory.PVP_UHC,
                p -> p.uhcItemScaler,
                (p, v) -> p.uhcItemScaler = v
        ));
        list.add(new ModuleDescriptor(
                "hitboxes_and_tint",
                "Hitboxes & Hit Color",
                "Custom F3+B hitbox colors and customizable damage flash",
                ModuleCategory.PVP_UHC,
                p -> p.hitboxesAndTint,
                (p, v) -> p.hitboxesAndTint = v,
                ModuleOption.cycle(
                        "Hitbox Color",
                        "Custom color applied to F3+B entity hitbox outlines",
                        p -> ClientPresets.hitboxDisplayLabel(p.hitboxColor),
                        p -> p.hitboxColor = ClientPresets.nextHitboxColor(p.hitboxColor)
                ),
                ModuleOption.toggle(
                        "Hide Eye-Level Line",
                        "Hides the red eye-height box and blue look line on F3+B",
                        p -> p.hideEyeLine,
                        (p, v) -> p.hideEyeLine = v
                ),
                ModuleOption.cycle(
                        "Hit Color (Tint)",
                        "Custom flash tint color when a player or mob is hurt",
                        p -> ClientPresets.hitTintDisplayLabel(p.hitTintColor),
                        p -> p.hitTintColor = ClientPresets.nextHitTintColor(p.hitTintColor)
                )
        ));
        list.add(new ModuleDescriptor(
                "time_weather_changer",
                "Time & Weather",
                "Lock local sky time and hide rain or snow",
                ModuleCategory.PERFORMANCE,
                p -> p.timeWeatherChanger,
                (p, v) -> p.timeWeatherChanger = v,
                ModuleOption.cycle(
                        "Sky Time",
                        "Set local sky time without affecting the server",
                        p -> ClientPresets.timeDisplayLabel(p.timePreset),
                        p -> p.timePreset = ClientPresets.nextTimePreset(p.timePreset)
                ),
                ModuleOption.toggle(
                        "Disable Weather",
                        "Hides rain, snow, and storm sky darkening",
                        p -> p.disableWeather,
                        (p, v) -> p.disableWeather = v
                )
        ));
        list.add(new ModuleDescriptor(
                "hud_telemetry",
                "Telemetry HUD",
                "Shows live FPS, click speed, server ping, and coordinates",
                ModuleCategory.HUD,
                p -> p.hudTelemetry,
                (p, v) -> p.hudTelemetry = v,
                ModuleOption.toggle(
                        "Show FPS",
                        "Display real-time frames per second",
                        p -> p.telemetryShowFps,
                        (p, v) -> p.telemetryShowFps = v
                ),
                ModuleOption.toggle(
                        "Show CPS",
                        "Display left and right clicks per second",
                        p -> p.telemetryShowCps,
                        (p, v) -> p.telemetryShowCps = v
                ),
                ModuleOption.toggle(
                        "Show Ping",
                        "Display server latency in milliseconds",
                        p -> p.telemetryShowPing,
                        (p, v) -> p.telemetryShowPing = v
                ),
                ModuleOption.toggle(
                        "Show Coords (XYZ)",
                        "Display your current X, Y, Z coordinates",
                        p -> p.telemetryShowCoords,
                        (p, v) -> p.telemetryShowCoords = v
                )
        ));
        list.add(new ModuleDescriptor(
                "hud_combat_status",
                "Combat Status HUD",
                "Displays equipped armor durability and active potion timers",
                ModuleCategory.HUD,
                p -> p.hudCombatStatus,
                (p, v) -> p.hudCombatStatus = v,
                ModuleOption.toggle(
                        "Show Armor Durability",
                        "Display remaining durability for equipped armor",
                        p -> p.combatShowArmor,
                        (p, v) -> p.combatShowArmor = v
                ),
                ModuleOption.toggle(
                        "Show Potion Timers",
                        "Display active potion names and countdown timers",
                        p -> p.combatShowPotions,
                        (p, v) -> p.combatShowPotions = v
                )
        ));
        list.add(new ModuleDescriptor(
                "hud_uhc_border",
                "UHC Border HUD",
                "Shows world border shrink timer at the top of the screen",
                ModuleCategory.HUD,
                p -> p.hudUhcBorder,
                (p, v) -> p.hudUhcBorder = v
        ));
        list.add(new ModuleDescriptor(
                "hud_vanilla_cleanup",
                "Vanilla HUD Cleanup",
                "Clean sidebar scoreboard, own F5 nametag, and TNT timers",
                ModuleCategory.HUD,
                p -> p.hudVanillaCleanup,
                (p, v) -> p.hudVanillaCleanup = v,
                ModuleOption.toggle(
                        "Hide Scoreboard Numbers",
                        "Hides the red score numbers along the scoreboard edge",
                        p -> p.hideScoreboardNumbers,
                        (p, v) -> p.hideScoreboardNumbers = v
                ),
                ModuleOption.toggle(
                        "Clean Scoreboard Bg",
                        "Uses a clean dark translucent scoreboard background",
                        p -> p.cleanScoreboardBackground,
                        (p, v) -> p.cleanScoreboardBackground = v
                ),
                ModuleOption.toggle(
                        "Own Nametag in F5",
                        "Shows your own nametag in third-person view",
                        p -> p.showOwnNametagInF5,
                        (p, v) -> p.showOwnNametagInF5 = v
                ),
                ModuleOption.toggle(
                        "TNT Countdown",
                        "Shows a live fuse timer above lit TNT",
                        p -> p.tntCountdownEnabled,
                        (p, v) -> p.tntCountdownEnabled = v
                )
        ));
        list.add(new ModuleDescriptor(
                "hud_keystrokes",
                "Keystrokes HUD",
                "On-screen movement keys, mouse buttons, and jump bar",
                ModuleCategory.HUD,
                p -> p.hudKeystrokes,
                (p, v) -> p.hudKeystrokes = v,
                ModuleOption.cycle(
                        "Label Mode",
                        "Show bound keys, WASD letters, or clean directional arrows",
                        p -> normalizeKeystrokesMode(p.keystrokesLabelMode),
                        p -> p.keystrokesLabelMode = nextKeystrokesMode(p.keystrokesLabelMode)
                ),
                ModuleOption.toggle(
                        "Show Mouse Buttons",
                        "Display left and right mouse buttons below movement keys",
                        p -> p.keystrokesShowMouse,
                        (p, v) -> p.keystrokesShowMouse = v
                ),
                ModuleOption.toggleWhen(
                        "Show CPS in Mouse",
                        "Display live click speed inside mouse buttons",
                        p -> p.keystrokesShowCps,
                        (p, v) -> p.keystrokesShowCps = v,
                        p -> p.keystrokesShowMouse
                ),
                ModuleOption.toggle(
                        "Show Spacebar",
                        "Display jump key bar at the bottom",
                        p -> p.keystrokesShowSpace,
                        (p, v) -> p.keystrokesShowSpace = v
                )
        ));
        return list;
    }

    public static String normalizeKeystrokesMode(String raw) {
        if ("WASD".equalsIgnoreCase(raw)) {
            return "WASD";
        }
        if ("ARROWS".equalsIgnoreCase(raw)) {
            return "ARROWS";
        }
        return "AUTO";
    }

    private static String nextKeystrokesMode(String current) {
        return switch (normalizeKeystrokesMode(current)) {
            case "AUTO" -> "WASD";
            case "WASD" -> "ARROWS";
            default -> "AUTO";
        };
    }
}
