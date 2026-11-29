package com.dikaofcx.dcode;

import android.accessibilityservice.AccessibilityService;
import android.os.Bundle;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityEvent;

import java.util.ArrayList;
import java.util.List;

/**
 * On-demand, user-approved accessibility boundary. This service intentionally does
 * nothing with accessibility events; all screen access is synchronous and explicit.
 * The caller must obtain the user's approval for each read/action before invoking it.
 */
public final class DcodeAccessibilityService extends AccessibilityService {
    private static final int MAX_SCREEN_TEXT_CHARS = 8 * 1024;
    private static volatile DcodeAccessibilityService instance;

    /** Returns the connected service, or null when Android has not connected it. */
    public static DcodeAccessibilityService getInstance() {
        return instance;
    }

    @Override
    protected void onServiceConnected() {
        super.onServiceConnected();
        instance = this;
    }

    @Override
    public void onAccessibilityEvent(AccessibilityEvent event) {
        // Deliberately ignore every event: never inspect or retain its content.
    }

    @Override
    public void onInterrupt() {
        // No ongoing operation to interrupt.
    }

    @Override
    public boolean onUnbind(android.content.Intent intent) {
        if (instance == this) {
            instance = null;
        }
        return super.onUnbind(intent);
    }

    /**
     * Reads visible text only when explicitly called after per-action user approval.
     * Returns at most 8 KiB of characters to the caller and retains no screen content.
     */
    public synchronized String readVisibleText() {
        AccessibilityNodeInfo root = getRootInActiveWindow();
        if (root == null) return "";
        StringBuilder result = new StringBuilder();
        try {
            appendVisibleText(root, result);
            return result.toString();
        } finally {
            root.recycle();
        }
    }

    private static void appendVisibleText(AccessibilityNodeInfo node, StringBuilder out) {
        if (node == null || out.length() >= MAX_SCREEN_TEXT_CHARS || !node.isVisibleToUser()) return;
        CharSequence text = node.getText();
        if (text != null && text.length() > 0) {
            if (out.length() > 0) out.append('\n');
            int remaining = MAX_SCREEN_TEXT_CHARS - out.length();
            if (remaining > 0) out.append(text, 0, Math.min(text.length(), remaining));
        }
        for (int i = 0; i < node.getChildCount() && out.length() < MAX_SCREEN_TEXT_CHARS; i++) {
            AccessibilityNodeInfo child = node.getChild(i);
            if (child != null) {
                try {
                    appendVisibleText(child, out);
                } finally {
                    child.recycle();
                }
            }
        }
    }

    /**
     * Clicks a visible, exact text match only when exactly one exists and a clickable
     * matching node/ancestor is available. Caller must obtain approval for this action.
     */
    public synchronized boolean clickExactText(String exactText) {
        if (exactText == null || exactText.length() == 0) return false;
        AccessibilityNodeInfo root = getRootInActiveWindow();
        if (root == null) return false;
        List<AccessibilityNodeInfo> matches = new ArrayList<>();
        try {
            collectExactVisibleMatches(root, exactText, matches);
            if (matches.size() != 1) return false;
            AccessibilityNodeInfo match = matches.get(0);
            AccessibilityNodeInfo target = null;
            try {
                AccessibilityNodeInfo current = AccessibilityNodeInfo.obtain(match);
                while (current != null) {
                    if (current.isVisibleToUser() && (current.isClickable()
                            || current.getActionList().contains(AccessibilityNodeInfo.AccessibilityAction.ACTION_CLICK))) {
                        target = current;
                        break;
                    }
                    AccessibilityNodeInfo parent = current.getParent();
                    current.recycle();
                    current = parent;
                }
                if (target == null) return false;
                try {
                    return target.performAction(AccessibilityNodeInfo.ACTION_CLICK);
                } finally {
                    target.recycle();
                }
            } finally {
                // target is recycled above; match is owned by matches and released below.
            }
        } finally {
            for (AccessibilityNodeInfo match : matches) match.recycle();
            root.recycle();
        }
    }

    private static void collectExactVisibleMatches(AccessibilityNodeInfo node, String exactText,
                                                    List<AccessibilityNodeInfo> matches) {
        if (node == null || matches.size() > 1 || !node.isVisibleToUser()) return;
        CharSequence text = node.getText();
        if (text != null && exactText.contentEquals(text)) {
            matches.add(AccessibilityNodeInfo.obtain(node));
            if (matches.size() > 1) return;
        }
        for (int i = 0; i < node.getChildCount() && matches.size() <= 1; i++) {
            AccessibilityNodeInfo child = node.getChild(i);
            if (child != null) {
                try {
                    collectExactVisibleMatches(child, exactText, matches);
                } finally {
                    child.recycle();
                }
            }
        }
    }

    /**
     * Sets text only in the currently input-focused, editable, non-password field.
     * Caller must obtain approval for this action; no keystroke injection is used.
     */
    public synchronized boolean typeIntoFocusedField(String text) {
        if (text == null) return false;
        AccessibilityNodeInfo root = getRootInActiveWindow();
        if (root == null) return false;
        AccessibilityNodeInfo focused = null;
        try {
            focused = root.findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
            if (focused == null || !focused.isVisibleToUser() || !focused.isFocused()
                    || !focused.isEditable() || focused.isPassword()) return false;
            Bundle args = new Bundle();
            args.putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text);
            return focused.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args);
        } finally {
            if (focused != null) focused.recycle();
            root.recycle();
        }
    }

    /** Performs the system Back action after the caller has obtained user approval. */
    public synchronized boolean goBack() {
        return performGlobalAction(GLOBAL_ACTION_BACK);
    }
}
