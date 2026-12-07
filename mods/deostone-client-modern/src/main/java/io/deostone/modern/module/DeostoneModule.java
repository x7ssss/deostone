package io.deostone.modern.module;

import io.deostone.modern.config.ProfileConfig;

public final class DeostoneModule {
    private final String id;
    private final String name;
    private final String description;
    private final Category category;
    private final boolean hudElement;
    private final ProfileConfig.ModuleState state;

    public DeostoneModule(
            String id,
            String name,
            String description,
            Category category,
            boolean hudElement,
            ProfileConfig.ModuleState state
    ) {
        this.id = id;
        this.name = name;
        this.description = description;
        this.category = category;
        this.hudElement = hudElement;
        this.state = state;
    }

    public String id() {
        return id;
    }

    public String name() {
        return name;
    }

    public String description() {
        return description;
    }

    public Category category() {
        return category;
    }

    public boolean isHudElement() {
        return hudElement;
    }

    public ProfileConfig.ModuleState state() {
        return state;
    }

    public boolean isEnabled() {
        return state.enabled;
    }

    public void toggle() {
        state.enabled = !state.enabled;
    }
}
