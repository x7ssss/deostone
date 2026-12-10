package io.deostone.modern.hud;

/**
 * Zero-allocation dirty-flag telemetry buffer for FPS (4 Hz), Ping, XYZ, and Facing.
 * Reuses internal StringBuilder instances and only rebuilds strings when values change.
 */
public final class HudTelemetryBuffer {
    private static final long FPS_UPDATE_INTERVAL_MS = 250L; // 4 Hz

    public static final int DIM_OTHER = 0;
    public static final int DIM_OVERWORLD = 1;
    public static final int DIM_NETHER = 2;

    private final StringBuilder topLine = new StringBuilder(48);
    private final StringBuilder posLine = new StringBuilder(72);

    private String cachedTop = "";
    private String cachedPos = "";

    private long lastFpsSampleMs = 0L;
    private int cachedFps = -1;
    private int cachedPing = Integer.MIN_VALUE;
    private boolean cachedShowFps = true;
    private boolean cachedShowPing = true;

    private int cachedX = Integer.MIN_VALUE;
    private int cachedY = Integer.MIN_VALUE;
    private int cachedZ = Integer.MIN_VALUE;
    private int cachedFacingIdx = -1;
    private int cachedDimKind = -1;
    private boolean cachedShowCoords = true;
    private boolean cachedShowNether = false;
    private boolean cachedHideXyz = false;
    private boolean cachedShowFacing = false;

    private static final String[] FACING_LABELS = {"S", "SW", "W", "NW", "N", "NE", "E", "SE"};

    public String updateTopLine(int currentFps, int pingMs, long nowMs, boolean showFps, boolean showPing) {
        if (!showFps && !showPing) {
            cachedShowFps = false;
            cachedShowPing = false;
            cachedTop = "";
            return "";
        }
        boolean fpsDirty = false;
        if (nowMs - lastFpsSampleMs >= FPS_UPDATE_INTERVAL_MS || cachedFps < 0) {
            lastFpsSampleMs = nowMs;
            if (currentFps != cachedFps) {
                cachedFps = currentFps;
                fpsDirty = true;
            }
        }
        boolean pingDirty = pingMs != cachedPing;
        if (pingDirty) {
            cachedPing = pingMs;
        }
        boolean flagsDirty = showFps != cachedShowFps || showPing != cachedShowPing;
        if (flagsDirty) {
            cachedShowFps = showFps;
            cachedShowPing = showPing;
        }
        if (fpsDirty || pingDirty || flagsDirty || cachedTop.isEmpty()) {
            topLine.setLength(0);
            if (showFps) {
                topLine.append(cachedFps).append(" FPS");
            }
            if (showPing && cachedPing >= 0) {
                if (topLine.length() > 0) {
                    topLine.append("  |  ");
                }
                topLine.append(cachedPing).append(" ms");
            } else if (showPing && !showFps) {
                topLine.append("-- ms");
            }
            cachedTop = topLine.toString();
        }
        return cachedTop;
    }

    public String updatePosLine(
            int blockX,
            int blockY,
            int blockZ,
            float yRot,
            int dimKind,
            boolean showCoords,
            boolean showNetherCoords,
            boolean hideXyz,
            boolean showFacing
    ) {
        boolean effectiveCoords = showCoords && !hideXyz;
        if (!effectiveCoords && !showFacing) {
            cachedShowCoords = showCoords;
            cachedShowNether = showNetherCoords;
            cachedHideXyz = hideXyz;
            cachedShowFacing = false;
            cachedPos = "";
            return "";
        }
        int facingIdx = facingIndex(yRot);
        boolean flagsDirty = showCoords != cachedShowCoords
                || showNetherCoords != cachedShowNether
                || hideXyz != cachedHideXyz
                || showFacing != cachedShowFacing
                || dimKind != cachedDimKind;
        boolean coordsDirty = effectiveCoords && (blockX != cachedX || blockY != cachedY || blockZ != cachedZ);
        if (coordsDirty || facingIdx != cachedFacingIdx || flagsDirty || cachedPos.isEmpty()) {
            cachedX = blockX;
            cachedY = blockY;
            cachedZ = blockZ;
            cachedFacingIdx = facingIdx;
            cachedDimKind = dimKind;
            cachedShowCoords = showCoords;
            cachedShowNether = showNetherCoords;
            cachedHideXyz = hideXyz;
            cachedShowFacing = showFacing;
            posLine.setLength(0);
            if (effectiveCoords) {
                posLine.append(blockX).append(", ").append(blockY).append(", ").append(blockZ);
                if (showNetherCoords) {
                    if (dimKind == DIM_OVERWORLD) {
                        posLine.append(" (N: ")
                                .append(Math.floorDiv(blockX, 8))
                                .append(", ")
                                .append(Math.floorDiv(blockZ, 8))
                                .append(')');
                    } else if (dimKind == DIM_NETHER) {
                        posLine.append(" (OW: ")
                                .append(blockX * 8)
                                .append(", ")
                                .append(blockZ * 8)
                                .append(')');
                    }
                }
            }
            if (showFacing) {
                if (posLine.length() > 0) {
                    posLine.append(" [").append(FACING_LABELS[facingIdx]).append(']');
                } else {
                    posLine.append("Facing: ").append(FACING_LABELS[facingIdx]);
                }
            }
            cachedPos = posLine.toString();
        }
        return cachedPos;
    }

    private static int facingIndex(float yRot) {
        float norm = ((yRot % 360.0f) + 360.0f) % 360.0f;
        return Math.round(norm / 45.0f) & 7;
    }
}
