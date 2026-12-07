package io.deostone.client.modules;

public enum ModuleCategory {
    ALL("All"),
    PERFORMANCE("Performance"),
    PVP_UHC("PvP / UHC"),
    HUD("HUD");

    private final String label;

    ModuleCategory(String label) {
        this.label = label;
    }

    public String label() {
        return label;
    }
}
