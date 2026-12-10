package io.deostone.modern.module;

import io.deostone.modern.config.ProfileConfig;

public final class DeostoneModule {
    private static final String[] EMPTY_ARRAY = new String[0];

    private final String id;
    private final String name;
    private final String description;
    private final Category category;
    private final boolean hudElement;
    private final ProfileConfig.ModuleState state;
    private final String[] searchAliases;
    private final String[] optionLabels;

    public DeostoneModule(
            String id,
            String name,
            String description,
            Category category,
            boolean hudElement,
            ProfileConfig.ModuleState state,
            String[] searchAliases,
            String[] optionLabels
    ) {
        this.id = id;
        this.name = name;
        this.description = description;
        this.category = category;
        this.hudElement = hudElement;
        this.state = state;
        this.searchAliases = searchAliases != null ? searchAliases : EMPTY_ARRAY;
        this.optionLabels = optionLabels != null ? optionLabels : EMPTY_ARRAY;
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

    public String[] searchAliases() {
        return searchAliases;
    }

    public String[] optionLabels() {
        return optionLabels;
    }

    public boolean isEnabled() {
        return state.enabled;
    }

    public void toggle() {
        state.enabled = !state.enabled;
    }

    public boolean isFavorite() {
        return state.favorite;
    }

    public void toggleFavorite() {
        state.favorite = !state.favorite;
    }
}
