package io.deostone.modern.module;

public enum Category {
    ALL("All"),
    PVP("PvP"),
    PERFORMANCE("Performance"),
    QOL("QoL"),
    HUD("HUD");

    private final String label;

    Category(String label) {
        this.label = label;
    }

    public String label() {
        return label;
    }
}
