package io.deostone.client.compliance;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import net.minecraft.client.Minecraft;
import net.minecraft.text.LiteralText;

import java.util.Collections;
import java.util.HashSet;
import java.util.Locale;
import java.util.Set;

/**
 * Non-overridable multiplayer server compliance engine.
 * Locks disallowed modules automatically on connect and notifies the player cleanly.
 */
public final class ServerComplianceEngine {
    public static final String MOD_FREELOOK = "freelook";
    public static final String MOD_UHC_ITEM_SCALER = "uhc_item_scaler";

    private String currentDomain = null;
    private final Set<String> lockedModules = new HashSet<>();
    private String toastMessage = null;
    private long toastExpiresAtMs = 0L;

    public void onServerConnect(String rawAddress) {
        lockedModules.clear();
        currentDomain = normalizeDomain(rawAddress);
        if (currentDomain == null) {
            return;
        }

        if (matchesDomain(currentDomain, "hypixel.net")
                || matchesDomain(currentDomain, "hoplite.gg")
                || matchesDomain(currentDomain, "rankedbridge.net")) {
            lockedModules.add(MOD_FREELOOK);
        }

        if (matchesDomain(currentDomain, "hoplite.gg")) {
            lockedModules.add(MOD_UHC_ITEM_SCALER);
        }

        if (!lockedModules.isEmpty()) {
            enforceAndNotify();
        }
    }

    public void onServerDisconnect() {
        currentDomain = null;
        lockedModules.clear();
        toastMessage = null;
        toastExpiresAtMs = 0L;
    }

    public boolean isModuleLocked(String moduleId) {
        return lockedModules.contains(moduleId);
    }

    public String currentDomain() {
        return currentDomain;
    }

    public Set<String> lockedModules() {
        return Collections.unmodifiableSet(lockedModules);
    }

    public String activeToast() {
        if (toastMessage != null && System.currentTimeMillis() <= toastExpiresAtMs) {
            return toastMessage;
        }
        toastMessage = null;
        return null;
    }

    public void reapplyIfConnected() {
        if (currentDomain != null && !lockedModules.isEmpty()) {
            enforceAndNotify();
        }
    }

    private void enforceAndNotify() {
        ProfileConfig profile = DeostoneClientMod.profile();
        boolean disabledAny = false;
        StringBuilder names = new StringBuilder();

        if (lockedModules.contains(MOD_FREELOOK) && profile.freelook) {
            profile.freelook = false;
            disabledAny = true;
            names.append("Freelook");
        }
        if (lockedModules.contains(MOD_UHC_ITEM_SCALER) && profile.uhcItemScaler) {
            profile.uhcItemScaler = false;
            if (disabledAny) {
                names.append(", ");
            }
            disabledAny = true;
            names.append("UHC Item Scaler");
        }

        DeostoneClientMod.perspective().forceDisableFreelook();

        if (disabledAny) {
            DeostoneClientMod.profiles().saveActiveProfile();
            String notice = "Compliance: disabled " + names + " on " + currentDomain;
            this.toastMessage = notice;
            this.toastExpiresAtMs = System.currentTimeMillis() + 4500L;

            Minecraft mc = Minecraft.getInstance();
            if (mc.player != null) {
                mc.player.sendMessage(new LiteralText("\u00a78[\u00a7cDeostone\u00a78] \u00a77" + notice));
            }
        }
    }

    private static String normalizeDomain(String raw) {
        if (raw == null || raw.isBlank()) {
            return null;
        }
        String s = raw.trim().toLowerCase(Locale.ROOT);
        int colon = s.indexOf(':');
        if (colon >= 0) {
            s = s.substring(0, colon);
        }
        while (s.endsWith(".")) {
            s = s.substring(0, s.length() - 1);
        }
        return s.isEmpty() ? null : s;
    }

    private static boolean matchesDomain(String domain, String suffix) {
        return domain.equals(suffix) || domain.endsWith("." + suffix);
    }
}
