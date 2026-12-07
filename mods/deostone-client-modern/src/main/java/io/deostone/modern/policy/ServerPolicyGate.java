package io.deostone.modern.policy;

import net.minecraft.client.Minecraft;
import net.minecraft.network.chat.Component;

import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.Locale;
import java.util.Map;
import java.util.Set;

/**
 * Server-policy compliance gate for competitive multiplayer servers.
 * Detects the connected server address on join, resets on disconnect, and
 * enforces per-server module restrictions via {@link #isModuleRestricted(String)}.
 */
public final class ServerPolicyGate {
    private static final Map<String, Set<String>> BUILTIN_POLICIES;

    static {
        Map<String, Set<String>> map = new LinkedHashMap<>();
        // Future competitive-restricted modules (e.g. freelook, waypoints) are locked automatically.
        // custom_crosshair, snaplook, and nick_hider are 100% server-safe and remain unrestricted.
        Set<String> competitiveRestricted = Set.of("freelook", "waypoints", "minimap", "entity_radar");
        map.put("hypixel.net", competitiveRestricted);
        map.put("hoplite.gg", competitiveRestricted);
        map.put("minemen.club", competitiveRestricted);
        map.put("donutsmp.net", competitiveRestricted);
        map.put("pvplegacy.net", competitiveRestricted);
        BUILTIN_POLICIES = Collections.unmodifiableMap(map);
    }

    private String connectedHost;
    private String activePolicyDomain;
    private Set<String> activeRestrictions = Set.of();

    public void onJoinServer(String rawAddress, Minecraft mc) {
        String host = normalizeHost(rawAddress);
        this.connectedHost = host;
        this.activePolicyDomain = matchPolicyDomain(host);
        this.activeRestrictions = activePolicyDomain != null
                ? BUILTIN_POLICIES.getOrDefault(activePolicyDomain, Set.of())
                : Set.of();

        if (activePolicyDomain != null && mc != null && mc.gui != null && mc.gui.hud != null) {
            mc.gui.hud.getChat().addClientSystemMessage(
                    Component.literal("§8[§cDeostone§8] §7Server policy active for §f" + activePolicyDomain + " §7(competitive-safe mode).")
            );
        }
    }

    public void onDisconnect() {
        this.connectedHost = null;
        this.activePolicyDomain = null;
        this.activeRestrictions = Set.of();
    }

    public boolean isModuleRestricted(String moduleId) {
        if (moduleId == null || activePolicyDomain == null) {
            return false;
        }
        return activeRestrictions.contains(moduleId);
    }

    public String connectedHost() {
        return connectedHost;
    }

    public String activePolicyDomain() {
        return activePolicyDomain;
    }

    private static String normalizeHost(String rawAddress) {
        if (rawAddress == null) {
            return "";
        }
        String host = rawAddress.trim().toLowerCase(Locale.ROOT);
        int colonIdx = host.indexOf(':');
        if (colonIdx >= 0) {
            host = host.substring(0, colonIdx);
        }
        while (host.endsWith(".")) {
            host = host.substring(0, host.length() - 1);
        }
        return host;
    }

    private static String matchPolicyDomain(String host) {
        if (host == null || host.isEmpty()) {
            return null;
        }
        for (String domain : BUILTIN_POLICIES.keySet()) {
            if (host.equals(domain) || host.endsWith("." + domain)) {
                return domain;
            }
        }
        return null;
    }
}
