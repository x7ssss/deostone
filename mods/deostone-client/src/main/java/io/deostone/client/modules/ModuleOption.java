package io.deostone.client.modules;

import io.deostone.client.config.ProfileConfig;

import java.util.function.BiConsumer;
import java.util.function.Consumer;
import java.util.function.Function;
import java.util.function.Predicate;

/**
 * Configurable sub-option belonging to a module (boolean toggle or cycle choice).
 */
public final class ModuleOption {
    public enum Kind {
        TOGGLE,
        CYCLE
    }

    public final String label;
    public final String description;
    public final Kind kind;
    private final Function<ProfileConfig, Boolean> boolGetter;
    private final BiConsumer<ProfileConfig, Boolean> boolSetter;
    private final Function<ProfileConfig, String> valueGetter;
    private final Consumer<ProfileConfig> cycleAction;
    private final Predicate<ProfileConfig> visiblePredicate;

    private ModuleOption(
            String label,
            String description,
            Kind kind,
            Function<ProfileConfig, Boolean> boolGetter,
            BiConsumer<ProfileConfig, Boolean> boolSetter,
            Function<ProfileConfig, String> valueGetter,
            Consumer<ProfileConfig> cycleAction,
            Predicate<ProfileConfig> visiblePredicate
    ) {
        this.label = label;
        this.description = description;
        this.kind = kind;
        this.boolGetter = boolGetter;
        this.boolSetter = boolSetter;
        this.valueGetter = valueGetter;
        this.cycleAction = cycleAction;
        this.visiblePredicate = visiblePredicate;
    }

    public static ModuleOption toggle(
            String label,
            String description,
            Function<ProfileConfig, Boolean> getter,
            BiConsumer<ProfileConfig, Boolean> setter
    ) {
        return toggleWhen(label, description, getter, setter, p -> true);
    }

    public static ModuleOption toggleWhen(
            String label,
            String description,
            Function<ProfileConfig, Boolean> getter,
            BiConsumer<ProfileConfig, Boolean> setter,
            Predicate<ProfileConfig> visibleWhen
    ) {
        return new ModuleOption(label, description, Kind.TOGGLE, getter, setter, null, null, visibleWhen);
    }

    public static ModuleOption cycle(
            String label,
            String description,
            Function<ProfileConfig, String> valueGetter,
            Consumer<ProfileConfig> cycleAction
    ) {
        return new ModuleOption(label, description, Kind.CYCLE, null, null, valueGetter, cycleAction, p -> true);
    }

    public boolean isVisible(ProfileConfig profile) {
        return visiblePredicate.test(profile);
    }

    public boolean isToggleOn(ProfileConfig profile) {
        return kind == Kind.TOGGLE && Boolean.TRUE.equals(boolGetter.apply(profile));
    }

    public String displayValue(ProfileConfig profile) {
        if (kind == Kind.CYCLE) {
            return valueGetter.apply(profile);
        }
        return isToggleOn(profile) ? "ON" : "OFF";
    }

    public void activate(ProfileConfig profile) {
        if (!isVisible(profile)) {
            return;
        }
        if (kind == Kind.CYCLE) {
            cycleAction.accept(profile);
        } else {
            boolSetter.accept(profile, !Boolean.TRUE.equals(boolGetter.apply(profile)));
        }
    }
}
