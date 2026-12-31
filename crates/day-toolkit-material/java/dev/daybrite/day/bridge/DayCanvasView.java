// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

package dev.daybrite.day.bridge;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.Rect;
import android.graphics.RectF;
import android.graphics.pdf.PdfDocument;
import android.os.Build;
import android.text.InputType;
import android.view.KeyCharacterMap;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.text.Editable;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Set;

/** Replays day's display list (§11). Ops arrive dp-encoded; drawing scales by density. */
public class DayCanvasView extends View {
    /** The day node this canvas renders: focus and keys are reported against it. */
    final long id;
    double[] nums = new double[0];
    String[] texts = new String[0];
    /** The geometry channel (day_spec::encode_ops_with_geometry): path and polygon points as
     *  numbers, where the texts channel would otherwise carry them. */
    double[] geometry = new double[0];

    /** Whether the app asked for the CPU (docs/canvas.md "Choosing a renderer"). */
    private final boolean cpu;
    /** Whether the list being shown casts shadows. */
    private boolean shadows = false;

    public DayCanvasView(Context c, long id, boolean cpu) {
        super(c);
        this.id = id;
        this.cpu = cpu;
        // Focus, and with it the keyboard (docs/focus.md, docs/menus.md): a canvas is the one
        // built-in piece with no native control under it, so nothing else would ever make it
        // the focused view. Focusable IN TOUCH MODE, or `requestFocus` refuses it on a phone.
        setFocusable(true);
        setFocusableInTouchMode(true);
        if (Build.VERSION.SDK_INT >= 26) {
            // Neither the grey wash Android lays over a focused view once a key is pressed,
            // nor the scroll that brings a newly focused view fully into sight: the app draws
            // its own selection, and a press on a tall canvas must not jump the page.
            setDefaultFocusHighlightEnabled(false);
            setRevealOnFocusHint(false);
        }
    }

    // A press focuses the canvas, the way tapping a text field does, but only when the app
    // hung `.on_key` on it: in touch mode a focus move is not free (it can dismiss a raised
    // soft keyboard), so a canvas that wants no keys leaves focus where it was. This runs
    // before the touch listener that carries the gestures, which still sees the press.
    @Override public boolean dispatchTouchEvent(MotionEvent ev) {
        if (ev.getActionMasked() == MotionEvent.ACTION_DOWN && !isFocused()
                && DayBridge.nativeHandlesKeys(id)) {
            requestFocus();
        }
        return super.dispatchTouchEvent(ev);
    }

    // Report focus both ways, so `.focused(signal)` binds two-way and dayscript's
    // `assert_focused` can see it.
    @Override protected void onFocusChanged(boolean gained, int direction, Rect previous) {
        super.onFocusChanged(gained, direction, previous);
        // Keys held when focus goes are not this node's to release (docs/menus.md).
        if (!gained) forgetKeys(id);
        DayBridge.nativeOnEvent(id, DayBridge.K_FOCUS_CHANGED, gained ? 1 : 0, null);
        // The soft keyboard follows focus for a canvas that took the whole keyboard, the way it
        // follows a text field's (docs/menus.md "The full route").
        if (DayBridge.nativeHandlesText(id)) {
            InputMethodManager imm = (InputMethodManager) getContext()
                    .getSystemService(Context.INPUT_METHOD_SERVICE);
            if (imm == null) return;
            if (gained) imm.showSoftInput(this, 0);
            else {
                // A composition in progress goes with the focus: the input method is told
                // to start over, so it does not commit into whatever is focused next.
                imm.restartInput(this);
                imm.hideSoftInputFromWindow(getWindowToken(), 0);
            }
        }
    }

    // A hardware key while this canvas has focus. A key the route does not carry, and every
    // key when the app registered no handler for the node, goes to `super`, so an unclaimed
    // arrow still moves focus between views.
    @Override public boolean onKeyDown(int keyCode, KeyEvent ev) {
        if (sendKey(id, keyCode, ev)) return true;
        return super.onKeyDown(keyCode, ev);
    }

    @Override public boolean onKeyUp(int keyCode, KeyEvent ev) {
        if (sendKey(id, keyCode, ev)) return true;
        return super.onKeyUp(keyCode, ev);
    }

    /** The phase bits beside the modifier mask on the key wire (day_spec::KeyPhase::from_wire). */
    static final int REPEAT = 1 << 8, UP = 1 << 9;

    /** The keys whose down was delivered, per node: key code to the name it went down as, so
     *  its release goes to the same node under the same name and nowhere else. */
    private static final java.util.HashMap<Long, android.util.SparseArray<String>> held =
            new java.util.HashMap<>();

    /** The node lost focus: the keys it holds are released elsewhere, or not at all. */
    static void forgetKeys(long id) {
        held.remove(id);
    }

    /** Deliver a hardware key to node `id` on whichever route it took (docs/menus.md), with its
     *  phase, and say whether it was claimed. Shared with the focusable containers. A key
     *  repeats (`getRepeatCount`) and comes up (`ACTION_UP`) only for the node its down was
     *  delivered to; an up never carries text. */
    static boolean sendKey(long id, int keyCode, KeyEvent ev) {
        android.util.SparseArray<String> down = held.get(id);
        if (ev.getAction() == KeyEvent.ACTION_UP) {
            String name = down == null ? null : down.get(keyCode);
            if (name == null) return false;
            down.remove(keyCode);
            DayBridge.nativeOnEvent(id, DayBridge.K_KEY, modifiers(ev) | UP, name);
            return true;
        }
        if (ev.getAction() != KeyEvent.ACTION_DOWN) return false;
        boolean repeat = ev.getRepeatCount() > 0;
        if (repeat && (down == null || down.get(keyCode) == null)) return false;
        if (!DayBridge.nativeHandlesKeys(id)) return false;
        int phase = repeat ? REPEAT : 0;
        String name;
        if (!DayBridge.nativeHandlesText(id)) {
            name = keyName(keyCode, ev);
            if (name == null) return false;
            DayBridge.nativeOnEvent(id, DayBridge.K_KEY, modifiers(ev) | phase, name);
        } else {
            // The full route: a key that types nothing or a chord is a key, what typed is text.
            name = fullKeyName(keyCode, ev);
            if (name == null) return false;
            int mods = modifiers(ev);
            boolean altgr = ev.isAltPressed() && name.equals(altGrText(ev));
            if (altgr) {
                DayBridge.nativeOnEvent(id, DayBridge.K_TEXT, (mods & 1) | phase, name);
            } else if (NAMED.contains(name) || (mods & (2 | 4 | 8)) != 0) {
                DayBridge.nativeOnEvent(id, DayBridge.K_KEY, mods | phase, name);
            } else {
                DayBridge.nativeOnEvent(id, DayBridge.K_TEXT, mods | phase, name);
            }
        }
        if (!repeat) {
            if (down == null) { down = new android.util.SparseArray<>(); held.put(id, down); }
            down.put(keyCode, name);
        }
        return true;
    }

    /** The web names of the keys that type nothing (`day_spec::KeyEvent::NAMED`). */
    static final Set<String> NAMED = new HashSet<>(Arrays.asList(
            "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Enter", "Tab", "Escape", "Backspace",
            "Delete", "Home", "End", "PageUp", "PageDown", "Insert", "F1", "F2", "F3", "F4", "F5", "F6",
            "F7", "F8", "F9", "F10", "F11", "F12"));

    /** The day modifier mask for a key event: shift 1, primary 2, alt 4, control 8. Ctrl is
     *  both the primary key and the Control key here, as on every platform without ⌘. */
    static int modifiers(KeyEvent ev) {
        int mods = 0;
        if (ev.isShiftPressed()) mods |= 1;
        if (ev.isCtrlPressed()) mods |= 2 | 8;
        if (ev.isAltPressed()) mods |= 4;
        return mods;
    }

    /** The day name for a hardware key on the full route (docs/menus.md "The full route"): a
     *  key that types nothing by its web name, one that types text by that text. Under Ctrl or
     *  Alt the unmodified character names it, so Ctrl+C is "c" with the modifier set. Null for
     *  a press that types nothing (a lone modifier, a dead key) and for a Meta chord. */
    static String fullKeyName(int keyCode, KeyEvent ev) {
        switch (keyCode) {
            case KeyEvent.KEYCODE_DPAD_LEFT: return "ArrowLeft";
            case KeyEvent.KEYCODE_DPAD_RIGHT: return "ArrowRight";
            case KeyEvent.KEYCODE_DPAD_UP: return "ArrowUp";
            case KeyEvent.KEYCODE_DPAD_DOWN: return "ArrowDown";
            case KeyEvent.KEYCODE_ENTER: case KeyEvent.KEYCODE_NUMPAD_ENTER: return "Enter";
            case KeyEvent.KEYCODE_TAB: return "Tab";
            case KeyEvent.KEYCODE_ESCAPE: return "Escape";
            case KeyEvent.KEYCODE_DEL: return "Backspace";
            case KeyEvent.KEYCODE_FORWARD_DEL: return "Delete";
            case KeyEvent.KEYCODE_MOVE_HOME: return "Home";
            case KeyEvent.KEYCODE_MOVE_END: return "End";
            case KeyEvent.KEYCODE_PAGE_UP: return "PageUp";
            case KeyEvent.KEYCODE_PAGE_DOWN: return "PageDown";
            case KeyEvent.KEYCODE_INSERT: return "Insert";
            default: break;
        }
        if (keyCode >= KeyEvent.KEYCODE_F1 && keyCode <= KeyEvent.KEYCODE_F12) {
            return "F" + (keyCode - KeyEvent.KEYCODE_F1 + 1);
        }
        if (ev.isMetaPressed()) return null;
        // A layout that types a character under Alt (its AltGr: the @ on a German one) is
        // typing, not chording: that character is the name, and `sendKey` sends it as text.
        String altgr = altGrText(ev);
        if (altgr != null) return altgr;
        int meta = ev.getMetaState() & ~(KeyEvent.META_CTRL_MASK | KeyEvent.META_ALT_MASK);
        int c = ev.getUnicodeChar(meta);
        if (c == 0 || (c & KeyCharacterMap.COMBINING_ACCENT) != 0 || Character.isISOControl(c)) return null;
        return new String(Character.toChars(c));
    }

    /** The character a key types under Alt on this layout when that differs from what it
     *  types without, or null: an Alt that chords types nothing. */
    static String altGrText(KeyEvent ev) {
        if (!ev.isAltPressed() || ev.isCtrlPressed()) return null;
        int with = ev.getUnicodeChar(ev.getMetaState() & ~KeyEvent.META_CTRL_MASK);
        int without = ev.getUnicodeChar(ev.getMetaState() & ~(KeyEvent.META_CTRL_MASK | KeyEvent.META_ALT_MASK));
        if (with == 0 || with == without || (with & KeyCharacterMap.COMBINING_ACCENT) != 0
                || Character.isISOControl(with)) return null;
        return new String(Character.toChars(with));
    }

    // The soft keyboard's way in (docs/menus.md "The full route"): a canvas that took the whole
    // keyboard is an input target whose "text" is the key stream. Raw text, with the
    // suggestions and the auto-correction off: a terminal wants what was typed. The
    // connection keeps the editable the contract asks for, so an input method can compose in
    // it (a Pinyin reading, a word being suggested) the way it would in a field; nothing
    // reaches Day until the composition is committed or finished, and then the committed
    // text goes once, as text. Its delete is Backspace, its action key is Enter, and a key
    // event it synthesizes (an arrow on a keyboard with one) takes the hardware route above.
    @Override public InputConnection onCreateInputConnection(EditorInfo out) {
        if (!DayBridge.nativeHandlesText(id)) return super.onCreateInputConnection(out);
        out.inputType = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD;
        out.imeOptions = EditorInfo.IME_ACTION_NONE | EditorInfo.IME_FLAG_NO_EXTRACT_UI
                | EditorInfo.IME_FLAG_NO_FULLSCREEN;
        return new BaseInputConnection(this, true) {
            /** Send what the editable holds, once, and empty it. */
            private void flush() {
                Editable e = getEditable();
                if (e == null) return;
                String t = e.toString();
                e.clear();
                if (!t.isEmpty()) DayBridge.nativeOnEvent(id, DayBridge.K_TEXT, 0, t);
            }
            @Override public boolean commitText(CharSequence text, int newCursorPosition) {
                // The contract: the composing region is replaced by the text. Let the base
                // class edit the editable, then deliver whatever it holds.
                boolean ok = super.commitText(text, newCursorPosition);
                flush();
                return ok;
            }
            @Override public boolean finishComposingText() {
                // The composition became final without a commit of its own.
                boolean ok = super.finishComposingText();
                flush();
                return ok;
            }
            @Override public boolean deleteSurroundingText(int before, int after) {
                // With nothing composing there is nothing to delete here: the deletes are
                // key presses for the piece. Under a composition the base class edits it.
                Editable e = getEditable();
                if (e != null && e.length() > 0) return super.deleteSurroundingText(before, after);
                for (int i = 0; i < before; i++) {
                    DayBridge.nativeOnEvent(id, DayBridge.K_KEY, 0, "Backspace");
                }
                for (int i = 0; i < after; i++) {
                    DayBridge.nativeOnEvent(id, DayBridge.K_KEY, 0, "Delete");
                }
                return true;
            }
            @Override public boolean deleteSurroundingTextInCodePoints(int before, int after) {
                Editable e = getEditable();
                if (e != null && e.length() > 0) return super.deleteSurroundingTextInCodePoints(before, after);
                return deleteSurroundingText(before, after);
            }
            @Override public boolean performEditorAction(int action) {
                flush();
                DayBridge.nativeOnEvent(id, DayBridge.K_KEY, 0, "Enter");
                return true;
            }
            @Override public boolean sendKeyEvent(KeyEvent ev) {
                // A key the input method sends as an event (its Enter, a hardware-style
                // key): the same route a physical press takes, after any composition.
                if (ev.getAction() == KeyEvent.ACTION_DOWN) { flush(); return onKeyDown(ev.getKeyCode(), ev); }
                if (ev.getAction() == KeyEvent.ACTION_UP) onKeyUp(ev.getKeyCode(), ev);
                return true;
            }
        };
    }

    @Override public boolean onCheckIsTextEditor() {
        return DayBridge.nativeHandlesText(id);
    }

    /** The day name for a key the route carries (docs/menus.md), or null. Android draws no
     *  menu bar, so no accelerator owns the delete keys and they ride the route too. A digit
     *  is named by what it types, main row or keypad, and never under Ctrl, Alt or Meta,
     *  which belong to shortcuts. */
    static String keyName(int keyCode, KeyEvent ev) {
        switch (keyCode) {
            case KeyEvent.KEYCODE_DPAD_LEFT: return "ArrowLeft";
            case KeyEvent.KEYCODE_DPAD_RIGHT: return "ArrowRight";
            case KeyEvent.KEYCODE_DPAD_UP: return "ArrowUp";
            case KeyEvent.KEYCODE_DPAD_DOWN: return "ArrowDown";
            case KeyEvent.KEYCODE_DEL: return "Backspace";
            case KeyEvent.KEYCODE_FORWARD_DEL: return "Delete";
            default: break;
        }
        if (ev.isCtrlPressed() || ev.isAltPressed() || ev.isMetaPressed()) return null;
        int c = ev.getUnicodeChar();
        return c >= '0' && c <= '9' ? String.valueOf((char) c) : null;
    }

    public void setOps(double[] n, String joined, double[] geom) {
        nums = n;
        texts = splitTexts(joined);
        geometry = geom;
        boolean shadow = false, blend = false;
        for (int i = 0; i + 8 < n.length; i += 9) {
            int k = (int) n[i];
            if (k == 24) shadow = true;
            else if (k == 25 || (k == 26 && n[i + 3] == 1)) blend = true;
        }
        blends = blend;
        shadows = shadow;
        chooseLayer(getWidth(), getHeight());
        invalidate();
    }

    @Override protected void onSizeChanged(int w, int h, int oldW, int oldH) {
        super.onSizeChanged(w, h, oldW, oldH);
        chooseLayer(w, h);
    }

    /** The CPU draws a view through a software layer. Before API 28 so does a list that casts
     *  shadows: a hardware canvas drops mask filters there, and the blur of a shadow is one. The
     *  layer is also a compositing group, which is what the blend modes need. Android shows
     *  nothing at all for a layer above its size limit, so a canvas that large stays without. */
    private void chooseLayer(int w, int h) {
        boolean software = (cpu || (shadows && Build.VERSION.SDK_INT < 28))
                && 4L * w * h <= ViewConfiguration.get(getContext()).getScaledMaximumDrawingCacheSize();
        int layer = software ? LAYER_TYPE_SOFTWARE : LAYER_TYPE_NONE;
        if (getLayerType() != layer) setLayerType(layer, null);
    }

    /** Whether the list being shown sets a blend mode or masks (docs/canvas.md "Blend modes",
     *  "Layers"): such a list draws into a layer of its own, so a mode combines with what this
     *  canvas drew and never with the views behind it, and Erase leaves a hole those views show
     *  through. */
    private boolean blends = false;

    /** The texts channel as `setOps` and the exports receive it: one entry per record that
     *  carries text, joined with U+001F. Empties are kept, since the channel is positional. */
    static String[] splitTexts(String joined) {
        return joined == null || joined.isEmpty() ? new String[0] : joined.split("\u001F", -1);
    }

    // ---- Export (docs/canvas.md "Exporting") ------------------------------------------------

    /** The platform's words for the last PDF export that failed, read by Rust after a null
     *  answer. PDF exports run on the UI thread only, so one slot is enough; a bitmap export
     *  runs on a painting thread and carries its reason in its own answer. */
    private static String exportError = "";

    public static String exportError() {
        return exportError;
    }

    /** Render a display list into a new transparent ARGB_8888 bitmap of `pw` x `ph` pixels,
     *  the canvas scaled by `scale` so the ops' points land where the screen puts them, and
     *  store it under `id` in {@link DayBridge#bitmaps}, the table decoded bitmaps live in. So
     *  `imageEncode`, `imageRelease`, the image view and the canvas image op all take it. Null
     *  when it worked, else the platform's reason. Called from a painting thread (docs/canvas.md
     *  "Exporting"): a `Bitmap`-backed `Canvas` draws from any thread, the image table is
     *  concurrent, and the typeface cache is guarded. `geometry` is the third channel of
     *  day_spec::encode_ops_with_geometry. */
    public static String renderBitmap(long id, double[] nums, String textsJoined, double[] geometry,
            int pw, int ph, double scale) {
        try {
            Bitmap bmp = Bitmap.createBitmap(pw, ph, Bitmap.Config.ARGB_8888);
            Canvas cv = new Canvas(bmp);
            cv.scale((float) scale, (float) scale);
            new OpPainter().draw(cv, nums, splitTexts(textsJoined), geometry, (float) scale, false);
            DayBridge.bitmaps.put(id, bmp);
            return null;
        } catch (RuntimeException | OutOfMemoryError e) {
            // An exception thrown back across JNI would abort the process; the allocation is
            // the likely failure (a large bitmap against the per-app heap).
            return String.valueOf(e);
        }
    }

    /** Write one PDF page per entry of `numCounts`: page i replays the next `numCounts[i]`
     *  numbers and `textCounts[i]` texts, on a `sizes[2i]` x `sizes[2i+1]` page. PdfDocument
     *  pages are in PDF points already, so the canvas is not scaled, and they take whole points
     *  only. PdfDocument has no metadata API, so a title or author cannot be written. Null when
     *  the writer fails, with the reason in {@link #exportError}. */
    public static byte[] renderPdf(double[] nums, int[] numCounts, String textsJoined,
            int[] textCounts, double[] sizes) {
        String[] all = splitTexts(textsJoined);
        PdfDocument doc = new PdfDocument();
        try {
            // One painter for the document, so a path drawn on several pages parses once.
            OpPainter painter = new OpPainter();
            int ni = 0, ti = 0;
            for (int i = 0; i < numCounts.length; i++) {
                int w = Math.max(1, (int) Math.round(sizes[2 * i]));
                int h = Math.max(1, (int) Math.round(sizes[2 * i + 1]));
                PdfDocument.Page page =
                        doc.startPage(new PdfDocument.PageInfo.Builder(w, h, i + 1).create());
                double[] pageNums = java.util.Arrays.copyOfRange(
                        nums, Math.min(ni, nums.length), Math.min(ni + numCounts[i], nums.length));
                String[] pageTexts = java.util.Arrays.copyOfRange(
                        all, Math.min(ti, all.length), Math.min(ti + textCounts[i], all.length));
                ni += numCounts[i];
                ti += textCounts[i];
                painter.draw(page.getCanvas(), pageNums, pageTexts, null, PDF_PIXELS, true);
                doc.finishPage(page);
            }
            java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
            doc.writeTo(out);
            return out.toByteArray();
        } catch (java.io.IOException | RuntimeException | OutOfMemoryError e) {
            exportError = String.valueOf(e);
            return null;
        } finally {
            doc.close();
        }
    }

    /** Pixels per point for the parts of a PDF page that have to be pictures (a blurred or
     *  recolored layer, and a layer's shadow): 216 to the inch. Everything else stays vectors. */
    private static final float PDF_PIXELS = 3f;

    /** This view's painter, kept across frames so its Paint and path cache are reused. */
    private final OpPainter painter = new OpPainter();

    @Override protected void onDraw(Canvas cv) {
        float density = getResources().getDisplayMetrics().density;
        int saved = cv.save();
        // A parent that does not clip its children would let a drawing out of its frame.
        cv.clipRect(0f, 0f, getWidth(), getHeight());
        // The canvas is its own compositing group (docs/canvas.md "Blend modes"). Without the
        // layer a blend mode would read the window's pixels as its backdrop, and Erase would
        // punch through to whatever the window holds there (black) instead of to the view behind.
        if (blends) cv.saveLayer(null, null);
        cv.scale(density, density);
        painter.draw(cv, nums, texts, geometry, density, false);
        cv.restoreToCount(saved);
    }

    /** The one painter behind the screen and the exports (docs/canvas.md "Exporting"): it replays
     *  an encoded display list onto any Canvas, in canvas points (dp). The caller scales the
     *  canvas first: by the density for {@link #onDraw}, by the export scale for
     *  {@link #renderBitmap}, and not at all for a {@link #renderPdf} page, which is already in
     *  points. Everything a record leaves pending for the next one lives here, so an export
     *  never shares it with a view drawing at the same time. */
    static final class OpPainter {
        final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        /** Images draw with a paint of their own, so an alpha never leaks into a shape. */
        private final Paint imagePaint = new Paint(Paint.FILTER_BITMAP_FLAG);
        // A decoded kind-18 record (stroke style), applied to the next shape record only.
        private boolean stylePending = false;
        private int sCap = 0, sJoin = 0;
        private float sMiter = 10f, sPhase = 0f;
        private float[] sDash = null;
        /** Whether `paint` holds the plain pen: butt caps, miter joins, no dashes. */
        private boolean plainPen = false;
        // A decoded kind-19 record (font), applied to the next text record only (docs/fonts.md).
        private boolean fontPending = false;
        private int fWeight = 0;
        private boolean fItalic = false;
        private String fFamily = "";
        // A decoded kind-23 record (image source): the region, in the bitmap's own pixels, the
        // next image record draws instead of the whole bitmap.
        private boolean srcPending = false;
        private float isx = 0f, isy = 0f, isw = 0f, ish = 0f;
        // A decoded kind-20 record (stamp): how many places the next shape record is drawn at, and
        // where in the list their kind-21 records begin. They are read from there, never copied.
        private int stampN = 0, stampFrom = 0;

        /** Decoded geometry, keyed by the encoder's content key (day_spec::geometry_key). The key
         *  IS the content, so an entry can never go stale. Key 0 means the encoder offered none,
         *  and that geometry is built each time. */
        private final Kept<Long, android.graphics.Path> pathCache = new Kept<>();
        /** Gradient stops and dash patterns, keyed by the text they arrive as. */
        private final Kept<String, Stops> stopsCache = new Kept<>();
        private final Kept<String, float[]> dashCache = new Kept<>();

        /** The canvas records draw onto: the one {@link #draw} was given, or an open layer's. */
        private Canvas cv;
        /** Pixels of {@link #cv} per canvas point, which a layer's picture is made at. */
        private float unit = 1f;
        /** Whether this is a PDF page: vectors, whose own layers cannot recolor. */
        private boolean pdf = false;

        /** The geometry channel of the list being drawn, or null when the points ride the
         *  texts channel (a PDF page). Set by {@link #draw} for the records it replays. */
        private double[] geometry;

        /** A path from the texts channel (`spec`) or, when the list came with a geometry
         *  channel, from `count` numbers at `offset` in it (day_spec::path_numbers). */
        private android.graphics.Path cachedPath(double key, String spec, double offset, double count, int rule) {
            long k = (long) key;
            android.graphics.Path hit = k == 0 ? null : pathCache.get(k);
            if (hit != null) return hit;
            android.graphics.Path built = geometry != null
                    ? pathFromNumbers(geometry, (int) offset, (int) count, rule)
                    : parsePath(spec, rule);
            if (k != 0) pathCache.put(k, built);
            return built;
        }

        /** The polygon counterpart: "x,y x,y …", or `count` numbers at `offset` in the geometry
         *  channel (x y per point), as one closed path, cached the same way. Returns an EMPTY
         *  path when the payload held no points, which is what the callers already test for. */
        private android.graphics.Path cachedPolygon(double key, String pts, double offset, double count) {
            long k = (long) key;
            android.graphics.Path hit = k == 0 ? null : pathCache.get(k);
            if (hit != null) return hit;
            android.graphics.Path built = new android.graphics.Path();
            boolean first = true;
            if (geometry != null) {
                int end = Math.min(geometry.length, (int) offset + (int) count);
                for (int i = (int) offset; i + 1 < end; i += 2) {
                    float x = (float) geometry[i], y = (float) geometry[i + 1];
                    if (first) { built.moveTo(x, y); first = false; } else { built.lineTo(x, y); }
                }
            } else {
                NumberScanner in = new NumberScanner(pts);
                while (in.skipSpaces()) {
                    // A pair is "x,y"; a malformed pair is skipped up to the next space, as the
                    // split-based reader before this one skipped it.
                    if (!in.number()) { in.skipToken(); continue; }
                    float x = (float) in.value;
                    if (!in.eat(',') || !in.number()) { in.skipToken(); continue; }
                    float y = (float) in.value;
                    if (first) { built.moveTo(x, y); first = false; } else { built.lineTo(x, y); }
                }
            }
            if (!first) built.close();
            if (k != 0) pathCache.put(k, built);
            return built;
        }

        // A decoded kind-14 record (set-gradient): type (0 linear, 1 radial, 2 conic) + unit geometry +
        // parsed stops, the shader of the next shape record, resolved against that shape's bounds.
        private Stops gradient = null;
        private int gradType = 0;
        private float gsx, gsy, gex, gey;

        /** A gradient's stops, parsed from "offset,aarrggbb …". */
        private static final class Stops {
            int[] colors;
            float[] offsets;
        }

        /** The stops in `text`. A shader takes two or more, so a single one is there twice. */
        private Stops stops(String text) {
            Stops hit = stopsCache.get(text);
            if (hit != null) return hit;
            String[] parts = text.split(" ");
            int[] colors = new int[parts.length];
            float[] offsets = new float[parts.length];
            int n = 0;
            for (String pair : parts) {
                int comma = pair.indexOf(',');
                if (comma <= 0) continue;
                try {
                    offsets[n] = Float.parseFloat(pair.substring(0, comma));
                    colors[n] = (int) Long.parseLong(pair.substring(comma + 1), 16);
                    n++;
                } catch (NumberFormatException nfe) {
                    android.util.Log.w("Day", "gradient stop parse failed: " + pair, nfe);
                }
            }
            Stops out = new Stops();
            out.colors = Arrays.copyOf(colors, Math.max(n, 2));
            out.offsets = Arrays.copyOf(offsets, Math.max(n, 2));
            if (n < 2) { out.colors[1] = out.colors[0]; out.offsets[1] = 1f; }
            stopsCache.put(text, out);
            return out;
        }

        /** The dash pattern in `text`, or null for none. DashPathEffect needs an even count of at
         *  least two entries; an odd pattern repeats to become even, as on every other backend. */
        private float[] dashes(String text) {
            text = text.trim();
            if (text.isEmpty()) return null;
            float[] hit = dashCache.get(text);
            if (hit != null) return hit;
            String[] parts = text.split(" ");
            float[] dash = new float[parts.length % 2 == 0 ? parts.length : parts.length * 2];
            try {
                for (int q = 0; q < dash.length; q++) dash[q] = Float.parseFloat(parts[q % parts.length]);
            } catch (NumberFormatException nfe) {
                return null;
            }
            dashCache.put(text, dash);
            return dash;
        }

        /** Give the paint the pending gradient, if there is one, over `bounds`. */
        private void shade(RectF bounds) {
            if (gradient == null) return;
            android.graphics.Shader shader;
            if (gradType == 1) {
                // Radial, elliptical-to-bounds: circular in unit space (a,b = center gsx,gsy,
                // c = radius gex), stretched onto the bounds by the shader's local matrix.
                shader = new android.graphics.RadialGradient(gsx, gsy, Math.max(gex, 1e-4f),
                        gradient.colors, gradient.offsets, android.graphics.Shader.TileMode.CLAMP);
                scratch.setScale(Math.max(bounds.width(), 1e-4f), Math.max(bounds.height(), 1e-4f));
                scratch.postTranslate(bounds.left, bounds.top);
                shader.setLocalMatrix(scratch);
            } else if (gradType == 2) {
                // Conic (a,b = center gsx,gsy as a unit point, c = start angle gex): the
                // platform's sweep gradient, which turns clockwise from +x as the canvas's
                // angles do, rotated about its center to the start angle. Angles are canvas
                // angles, so the bounds place the center and never stretch the turn.
                float cx = bounds.left + gsx * bounds.width(), cy = bounds.top + gsy * bounds.height();
                shader = new android.graphics.SweepGradient(cx, cy, gradient.colors, gradient.offsets);
                scratch.setRotate(gex, cx, cy);
                shader.setLocalMatrix(scratch);
            } else {
                shader = new android.graphics.LinearGradient(
                        bounds.left + gsx * bounds.width(), bounds.top + gsy * bounds.height(),
                        bounds.left + gex * bounds.width(), bounds.top + gey * bounds.height(),
                        gradient.colors, gradient.offsets, android.graphics.Shader.TileMode.CLAMP);
            }
            paint.setShader(shader);
        }

        /** Set the paint to fill, or to stroke `width` wide in the pending style. Day's default is
         *  a butt cap and a miter join; a kind-18 record overrides them for one shape record. */
        private void pen(boolean fill, float width) {
            paint.setStyle(fill ? Paint.Style.FILL : Paint.Style.STROKE);
            if (!fill) paint.setStrokeWidth(width);
            if (stylePending) {
                paint.setStrokeCap(sCap == 1 ? Paint.Cap.ROUND : sCap == 2 ? Paint.Cap.SQUARE : Paint.Cap.BUTT);
                paint.setStrokeJoin(sJoin == 1 ? Paint.Join.ROUND : sJoin == 2 ? Paint.Join.BEVEL : Paint.Join.MITER);
                paint.setStrokeMiter(sMiter);
                paint.setPathEffect(sDash != null ? new android.graphics.DashPathEffect(sDash, sPhase) : null);
                plainPen = false;
            } else if (!plainPen) {
                paint.setStrokeCap(Paint.Cap.BUTT);
                paint.setStrokeJoin(Paint.Join.MITER);
                paint.setStrokeMiter(10f);
                paint.setPathEffect(null);
                plainPen = true;
            }
        }

        // ---- Graphics state (docs/canvas.md "Shadows", "Blend modes", "Layers") -------------
        // A kind-24 record sets the shadow and a kind-25 record the blend mode; both hold until
        // changed or until the restore that matches the save they were set under. Canvas saves
        // neither, so they ride a stack of their own beside `cv.save()`, together with the
        // transform the list has applied so far, which a shadow needs in order to stay out of it.
        // A kind-26 record (layer) is a save too, and the restore that matches it draws the layer.
        private int shColor = 0;
        private float shBlur = 0f, shDx = 0f, shDy = 0f;
        private int blend = 0;
        private final Matrix user = new Matrix();
        /** The stack: `depth` entries are in use, and the ones above are kept for the next save. */
        private final java.util.ArrayList<State> states = new java.util.ArrayList<>();
        private int depth = 0;
        /** Where the stamp being replayed moved the canvas, on top of {@link #user}. */
        private float stampX = 0f, stampY = 0f;

        private static final class State {
            int shColor, blend, saved;
            float shBlur, shDx, shDy, unit;
            final Matrix user = new Matrix();
            /** The picture of a layer drawn aside, or null: for a save, and for a layer the
             *  canvas keeps itself (`saveLayer`). */
            Offscreen aside;
        }

        /** A layer drawn on a canvas of its own: a bitmap, or on the GPU a RenderNode (`node`). */
        private static final class Offscreen {
            Canvas outer;
            Bitmap bitmap;
            Object node;
            boolean mask;
            float opacity;
            /** The picture's pixels per canvas point, and the blur's standard deviation in them. */
            float scale, sigma;
            /** Where the picture sits, in its pixels from the canvas's origin. */
            int left, top, width, height;
        }

        /** Remember the state, with `saved` the canvas's own save count to go back to. */
        private State pushState(int saved) {
            if (depth == states.size()) states.add(new State());
            State st = states.get(depth++);
            st.shColor = shColor; st.shBlur = shBlur; st.shDx = shDx; st.shDy = shDy;
            st.blend = blend;
            st.unit = unit;
            st.user.set(user);
            st.saved = saved;
            st.aside = null;
            return st;
        }

        /** End the save or the layer opened last. */
        private void popState() {
            if (depth == 0) return;
            State st = states.get(--depth);
            shColor = st.shColor; shBlur = st.shBlur; shDx = st.shDx; shDy = st.shDy;
            blend = st.blend;
            unit = st.unit;
            user.set(st.user);
            Offscreen aside = st.aside;
            if (aside != null) {
                st.aside = null;
                cv.restoreToCount(1);
                cv = aside.outer;
                drawAside(aside);
                user.set(st.user);
            }
            cv.restoreToCount(st.saved);
            applyBlend(paint, blend);
        }

        /** Begin a layer (docs/canvas.md "Layers"). The canvas keeps one itself when all it has
         *  to do is fade, recolor, blend or mask. A blur or a shadow needs the finished picture,
         *  so such a layer is drawn aside and {@link #drawAside} puts it down. */
        private void openLayer(float opacity, float blur, boolean mask, float[] colors) {
            boolean cast = !mask && shadowed();
            State st = null;
            if (blur > 0f || cast || (pdf && colors != null)) {
                Offscreen aside = asideFor(blur, cast);
                if (aside != null) {
                    aside.opacity = opacity;
                    aside.mask = mask;
                    aside.outer = cv;
                    st = pushState(cv.save());
                    st.aside = aside;
                    cv = aside.bitmap != null ? new Canvas(aside.bitmap) : Api31.record(aside.node);
                    if (colors != null) cv.saveLayer(null, filterPaint(colors));
                    cv.translate(-aside.left, -aside.top);
                    cv.scale(aside.scale, aside.scale);
                    cv.concat(user);
                    unit = aside.scale;
                }
            }
            if (st == null) {
                Paint p = new Paint();
                p.setAlpha(Math.round(opacity * 255f));
                if (mask) p.setXfermode(MASK); else applyBlend(p, blend);
                // Skia fades before it recolors. That is the same picture unless the matrix
                // reads or writes alpha, and then the two take a layer each.
                boolean apart = colors != null && opacity < 1f && !keepsAlpha(colors);
                if (colors != null && !apart) p.setColorFilter(new android.graphics.ColorMatrixColorFilter(colors));
                st = pushState(cv.saveLayer(null, p));
                if (apart) cv.saveLayer(null, filterPaint(colors));
            }
            shColor = 0; shBlur = 0f; shDx = 0f; shDy = 0f;
            blend = 0;
            applyBlend(paint, 0);
        }

        /** The most pixels a layer's picture on the GPU has: 64 MB of them. */
        private static final float MOST_PIXELS = 16f * 1024f * 1024f;

        /** Size up a picture for a layer: the clip, and around it the margin a blur or a shadow
         *  brings pixels in from. Null when nothing shows, or when there is no memory for it. */
        private Offscreen asideFor(float blur, boolean cast) {
            if (!user.invert(fromBase)) return null;
            cv.save();
            cv.concat(fromBase);
            boolean any = cv.getClipBounds(clipBox);
            cv.restore();
            if (!any) return null;
            // Three standard deviations each, and a blur measures two.
            float reach = blur * 1.5f
                    + (cast ? shBlur * 1.5f + Math.max(Math.abs(shDx), Math.abs(shDy)) : 0f);
            boolean gpu = cv.isHardwareAccelerated() && Build.VERSION.SDK_INT >= 31;
            Offscreen out = new Offscreen();
            out.scale = unit;
            out.sigma = blur / 2f * unit;
            if (!gpu && out.sigma >= 8f) {
                // A wide blur hides the resolution it was made at, and blurring by hand
                // (`blurPixels`) costs by the pixel.
                int by = (int) (out.sigma / 4f);
                out.scale /= by;
                out.sigma /= by;
            }
            if (cv.isHardwareAccelerated()) {
                // The GPU drops the effect of a layer larger than its largest texture, as it
                // did a whole bitmap before API 28 drew those in tiles, and it refuses a bitmap
                // of a hundred megabytes. On a canvas that tall, inside a scroller say, a
                // coarser picture is the better one.
                float wide = (clipBox.width() + 2f * reach) * out.scale;
                float high = (clipBox.height() + 2f * reach) * out.scale;
                float fit = (float) Math.sqrt(MOST_PIXELS / (wide * high));
                // Every GPU here takes 4096 pixels, and asking for its real limit waits for the
                // render thread, so only a larger layer asks.
                if ((gpu || Build.VERSION.SDK_INT < 28) && Math.max(wide, high) > 4096f) {
                    float most = Math.min(cv.getMaximumBitmapWidth(), cv.getMaximumBitmapHeight()) - 2f;
                    fit = Math.min(fit, most / Math.max(wide, high));
                }
                if (fit < 1f) {
                    out.scale *= fit;
                    out.sigma *= fit;
                }
            }
            out.left = (int) Math.floor((clipBox.left - reach) * out.scale);
            out.top = (int) Math.floor((clipBox.top - reach) * out.scale);
            out.width = Math.max(1, (int) Math.ceil((clipBox.right + reach) * out.scale) - out.left);
            out.height = Math.max(1, (int) Math.ceil((clipBox.bottom + reach) * out.scale) - out.top);
            if (gpu) {
                out.node = node(out);
                return out;
            }
            try {
                out.bitmap = Bitmap.createBitmap(out.width, out.height, Bitmap.Config.ARGB_8888);
                return out;
            } catch (RuntimeException | OutOfMemoryError e) {
                android.util.Log.w("Day", "no memory for a layer of " + out.width + " x " + out.height, e);
                return null;
            }
        }

        /** The RenderNodes layers are recorded in, `nodesUsed` of them by the drawing under way.
         *  Kept between drawings: each holds a GPU surface until it is collected, so an animated
         *  layer must not make a new one every frame. */
        private final java.util.ArrayList<Object> nodes = new java.util.ArrayList<>();
        private int nodesUsed = 0;

        private Object node(Offscreen at) {
            if (nodesUsed == nodes.size()) nodes.add(Api31.create());
            Object node = nodes.get(nodesUsed++);
            Api31.reset(node, at.left, at.top, at.width, at.height);
            return node;
        }

        /** Put a finished picture down where its layer was opened: blurred, faded, and under the
         *  shadow, the blend mode and the clip in force there. The caller restores the canvas and
         *  {@link #user} afterwards. */
        private void drawAside(Offscreen from) {
            if (!user.invert(fromBase)) return;
            cv.concat(fromBase); // canvas points, which the picture was measured in
            user.reset();
            if (from.node != null) {
                Object cast = !from.mask && shadowed() ? node(from) : null;
                cv.scale(1f / from.scale, 1f / from.scale);
                Api31.draw(cv, from.node, blurRadius(from.sigma), from.opacity, from.mask ? -1 : blend,
                        cast, shColor, blurRadius(shBlur / 2f * from.scale), shDx * from.scale, shDy * from.scale);
                return;
            }
            if (from.sigma > 0f) blurPixels(from.bitmap, from.sigma);
            RectF at = new RectF(from.left / from.scale, from.top / from.scale,
                    (from.left + from.width) / from.scale, (from.top + from.height) / from.scale);
            int alpha = Math.round(from.opacity * 255f);
            if (from.mask) {
                // A layer again, because the mask also clears what lies outside its picture.
                Paint p = new Paint();
                p.setXfermode(MASK);
                cv.saveLayer(null, p);
            } else if (shadowed()) {
                castImageShadow(from.bitmap, null, at, from.opacity);
                shadowOf = null;
                shadowAlpha = null;
            }
            imagePaint.setAlpha(alpha);
            applyBlend(imagePaint, from.mask ? 0 : blend);
            cv.drawBitmap(from.bitmap, null, at, imagePaint);
            // A software canvas has drawn it by now; the GPU's and a PDF's read it later.
            if (!pdf && !cv.isHardwareAccelerated()) from.bitmap.recycle();
        }

        private final Paint shadowPaint = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
        private final android.graphics.Path shapePath = new android.graphics.Path();
        private final android.graphics.Path silhouette = new android.graphics.Path();
        private final Matrix toBase = new Matrix(), fromBase = new Matrix(), scratch = new Matrix();
        private final RectF box = new RectF();
        private final Rect clipBox = new Rect();
        private float filterBlur = -1f;
        private android.graphics.MaskFilter filter;
        // The last image shadow: the blurred alpha of one bitmap region, kept while the same
        // image is drawn again with the same shadow.
        private Bitmap shadowOf, shadowAlpha;
        private float shadowAlphaSigma;
        private final int[] shadowAlphaAt = new int[2];
        private final Rect shadowOfSrc = new Rect();

        private boolean shadowed() {
            return (shColor >>> 24) != 0;
        }

        /** The mask filter for a shadow whose blur is `blur` canvas points, or null for a
         *  hard edge. Day's blur is twice the Gaussian's sigma; Android's blur radius maps to
         *  a sigma of 0.57735 x radius + 0.5 ({@link #blurRadius}). */
        private android.graphics.MaskFilter blurFilter(float blur) {
            if (blur != filterBlur) {
                float r = blurRadius(blur / 2f);
                filter = r > 0f ? new android.graphics.BlurMaskFilter(r, android.graphics.BlurMaskFilter.Blur.NORMAL) : null;
                filterBlur = blur;
            }
            return filter;
        }

        /** Cast the shadow of `local`, a shape in the list's current coordinates that the
         *  shared paint is about to fill or stroke: its silhouette (the stroked outline for a
         *  stroke, dashes included) is moved into canvas points, where the offset and the blur
         *  are measured, so a `Concat` scales the shape and never its shadow. */
        private void castShadow(android.graphics.Path local) {
            if (paint.getStyle() == Paint.Style.STROKE) {
                // False for a hairline, which has no outline to blur.
                if (!paint.getFillPath(local, silhouette)) return;
            } else {
                silhouette.set(local);
            }
            toBase.set(user);
            toBase.preTranslate(stampX, stampY);
            if (!toBase.invert(fromBase)) return; // a degenerate transform draws nothing either
            silhouette.transform(toBase);
            shadowPaint.setColor(shColor);
            shadowPaint.setMaskFilter(blurFilter(shBlur));
            applyBlend(shadowPaint, blend);
            cv.save();
            cv.concat(fromBase);
            cv.translate(shDx, shDy);
            cv.drawPath(silhouette, shadowPaint);
            cv.restore();
        }

        /** The shadow of an image drawn into `dst` at `opacity`. An opaque bitmap casts its
         *  rectangle; one with transparency casts its alpha, blurred in the bitmap's own
         *  pixels by the amount that comes out as the shadow's blur on the canvas. */
        private void castImageShadow(Bitmap bmp, Rect src, RectF dst, float opacity) {
            int alpha = Math.round((shColor >>> 24) * Math.max(0f, Math.min(1f, opacity)));
            int color = (shColor & 0x00FFFFFF) | (alpha << 24);
            if (alpha == 0) return;
            toBase.set(user);
            toBase.preTranslate(stampX, stampY);
            if (!toBase.invert(fromBase)) return;
            Bitmap mask = null;
            float kx = 0f, ky = 0f;
            if (bmp.hasAlpha()) {
                try {
                    int sw = src == null ? bmp.getWidth() : src.width();
                    int sh = src == null ? bmp.getHeight() : src.height();
                    kx = dst.width() / sw;
                    ky = dst.height() / sh;
                    // Canvas points per bitmap pixel, the transform included.
                    float[] m = new float[9];
                    toBase.getValues(m);
                    float scale = (float) Math.sqrt(Math.abs(m[0] * m[4] - m[1] * m[3]));
                    float sigma = (shBlur / 2f) / Math.max(1e-6f, (float) Math.sqrt(kx * ky) * scale);
                    boolean same = shadowAlpha != null && shadowOf == bmp && shadowAlphaSigma == sigma
                            && (src == null ? shadowOfSrc.isEmpty() : shadowOfSrc.equals(src));
                    if (!same) {
                        Bitmap piece = src == null ? bmp
                                : Bitmap.createBitmap(bmp, src.left, src.top, sw, sh);
                        Paint blur = null;
                        float r = blurRadius(sigma);
                        if (r > 0f) {
                            blur = new Paint();
                            blur.setMaskFilter(new android.graphics.BlurMaskFilter(
                                    r, android.graphics.BlurMaskFilter.Blur.NORMAL));
                        }
                        shadowAlpha = piece.extractAlpha(blur, shadowAlphaAt);
                        shadowOf = bmp;
                        shadowAlphaSigma = sigma;
                        if (src == null) shadowOfSrc.setEmpty(); else shadowOfSrc.set(src);
                    }
                    mask = shadowAlpha;
                } catch (RuntimeException | OutOfMemoryError e) {
                    // A bitmap whose pixels cannot be read (a hardware bitmap) or one too
                    // large to copy: it casts its rectangle instead.
                    mask = null;
                }
            }
            if (mask == null) {
                Paint.Style style = paint.getStyle();
                paint.setStyle(Paint.Style.FILL);
                int was = shColor;
                shColor = color;
                shapePath.rewind();
                shapePath.addRect(dst, android.graphics.Path.Direction.CW);
                castShadow(shapePath);
                shColor = was;
                paint.setStyle(style);
                return;
            }
            // The offset is in canvas points: bring it into the list's coordinates.
            float[] by = { shDx, shDy };
            fromBase.mapVectors(by);
            RectF at = new RectF(dst.left + shadowAlphaAt[0] * kx, dst.top + shadowAlphaAt[1] * ky,
                    dst.left + (shadowAlphaAt[0] + mask.getWidth()) * kx,
                    dst.top + (shadowAlphaAt[1] + mask.getHeight()) * ky);
            at.offset(by[0], by[1]);
            shadowPaint.setColor(color);
            shadowPaint.setMaskFilter(null);
            applyBlend(shadowPaint, blend);
            cv.drawBitmap(mask, null, at, shadowPaint);
        }

        /** Where copy `q` of the stamp goes, in the list's coordinates: four points a record. */
        private float stampAt(int q, int axis) {
            return (float) list[stampFrom + (q >> 2) * 9 + 1 + (q & 3) * 2 + axis];
        }

        private double[] list = new double[0];

        /** One of the shapes a canvas has a call for, by its record: a rect (0, 1), a rounded
         *  rect (2, 13; `e` its radius), an ellipse (3, 4), an arc of one (5; `e` start, `f`
         *  sweep) or a line (6, from left-top to right-bottom). */
        private void drawBuiltIn(int k, float l, float t, float r, float b, float e, float f) {
            switch (k) {
                case 0: case 1: cv.drawRect(l, t, r, b, paint); break;
                case 2: case 13: cv.drawRoundRect(l, t, r, b, e, e, paint); break;
                case 5: cv.drawArc(l, t, r, b, e, f, false, paint); break;
                case 6: cv.drawLine(l, t, r, b, paint); break;
                default: cv.drawOval(l, t, r, b, paint); break;
            }
        }

        private void builtIn(int k, float l, float t, float r, float b, float e, float f) {
            if (gradient == null && !shadowed()) {
                // Nothing here depends on where the canvas is, so a copy is the same call with
                // its numbers moved, which records one operation instead of four.
                if (stampN == 0) drawBuiltIn(k, l, t, r, b, e, f);
                for (int q = 0; q < stampN; q++) {
                    float x = stampAt(q, 0), y = stampAt(q, 1);
                    drawBuiltIn(k, l + x, t + y, r + x, b + y, e, f);
                }
                return;
            }
            box.set(Math.min(l, r), Math.min(t, b), Math.max(l, r), Math.max(t, b));
            shapePath.rewind();
            if (shadowed()) {
                android.graphics.Path.Direction cw = android.graphics.Path.Direction.CW;
                if (k == 0 || k == 1) shapePath.addRect(box, cw);
                else if (k == 2 || k == 13) shapePath.addRoundRect(box, e, e, cw);
                else if (k == 5) shapePath.addArc(box, e, f);
                else if (k == 6) { shapePath.moveTo(l, t); shapePath.lineTo(r, b); }
                else shapePath.addOval(box, cw);
            }
            shade(box);
            if (stampN == 0) {
                if (shadowed()) castShadow(shapePath);
                drawBuiltIn(k, l, t, r, b, e, f);
                return;
            }
            int saved = cv.save();
            for (int q = 0; q < stampN; q++) {
                moveToStamp(q);
                if (shadowed()) castShadow(shapePath);
                drawBuiltIn(k, l, t, r, b, e, f);
            }
            cv.restoreToCount(saved);
            stampX = 0f; stampY = 0f;
        }

        private void path(android.graphics.Path path) {
            if (path.isEmpty()) return;
            if (gradient != null) {
                path.computeBounds(box, true);
                shade(box);
            }
            if (stampN == 0) {
                if (shadowed()) castShadow(path);
                cv.drawPath(path, paint);
                return;
            }
            int saved = cv.save();
            for (int q = 0; q < stampN; q++) {
                moveToStamp(q);
                if (shadowed()) castShadow(path);
                cv.drawPath(path, paint);
            }
            cv.restoreToCount(saved);
            stampX = 0f; stampY = 0f;
        }

        /** Move the canvas from the copy it is at to copy `q`. */
        private void moveToStamp(int q) {
            float x = stampAt(q, 0), y = stampAt(q, 1);
            cv.translate(x - stampX, y - stampY);
            stampX = x; stampY = y;
        }

        /** Text at (x, y), hung on it by `anchor` (TextAnchor::pack, h * 4 + v). */
        private void text(String t, float x, float y, float size, int anchor) {
            paint.setStyle(Paint.Style.FILL);
            paint.setTextSize(size);
            paint.setTypeface(fontPending ? DayBridge.canvasTypeface(fFamily, fWeight, fItalic) : null);
            // drawText takes the BASELINE; the anchor positions the line box
            // (ascent + descent, Skia-style: ascent negative), the box measureText
            // reports — the same arithmetic as TextAnchor::offset in day-spec.
            paint.getFontMetrics(metrics);
            int ah = anchor / 4, av = anchor % 4;
            if (ah != 0) x -= paint.measureText(t) / (ah == 1 ? 2f : 1f);
            if (av == 0) y -= metrics.ascent;
            else if (av == 1) y -= (metrics.ascent + metrics.descent) / 2f;
            else if (av == 3) y -= metrics.descent; // and 2: `at` IS the baseline
            if (shadowed()) {
                // The glyph outlines are the silhouette (a color bitmap glyph, an
                // emoji, has none and casts nothing).
                paint.getTextPath(t, 0, t.length(), x, y, shapePath);
                castShadow(shapePath);
            }
            cv.drawText(t, x, y, paint);
            paint.setTypeface(null);
        }

        private final Paint.FontMetrics metrics = new Paint.FontMetrics();

        /** A bitmap, or the region of it a kind-23 record named, drawn into (x, y, w, h). A
         *  released one draws nothing rather than a placeholder: the canvas re-records on every
         *  tracked read, so a handle can be dropped between the record and this replay. */
        private void image(Bitmap bmp, float x, float y, float w, float h, float opacity) {
            if (bmp == null || !(w > 0 && h > 0)) return;
            RectF dst = box;
            Rect src = null;
            dst.set(x, y, x + w, y + h);
            if (srcPending) {
                // The region is in the bitmap's pixels, clamped to it with its
                // mapping into the rect kept (day_spec::clamp_image_source); an
                // empty intersection draws nothing. `drawBitmap` takes the source
                // as an int Rect, so its edges round to whole pixels.
                float x0 = Math.max(0f, isx), y0 = Math.max(0f, isy);
                float x1 = Math.min(bmp.getWidth(), isx + isw);
                float y1 = Math.min(bmp.getHeight(), isy + ish);
                if (!(isw > 0f && ish > 0f && x1 > x0 && y1 > y0)) return;
                float kx = w / isw, ky = h / ish;
                dst.set(x + (x0 - isx) * kx, y + (y0 - isy) * ky, x + (x1 - isx) * kx, y + (y1 - isy) * ky);
                src = clipBox;
                src.set(Math.round(x0), Math.round(y0), Math.round(x1), Math.round(y1));
            }
            if (shadowed()) castImageShadow(bmp, src, dst, opacity);
            imagePaint.setAlpha(Math.round(Math.max(0f, Math.min(1f, opacity)) * 255f));
            applyBlend(imagePaint, blend);
            cv.drawBitmap(bmp, src, dst, imagePaint);
        }

        /** Copies of a bitmap over (x, y, w, h), each `tw` by `th`, the first at its corner
         *  (docs/images.md "Tiling"). */
        private void tile(Bitmap bmp, float x, float y, float w, float h, float tw, float th) {
            if (bmp == null || !(w > 0 && h > 0 && tw > 0 && th > 0)) return;
            // Holes in the image are holes in its shadow, which takes the drawn picture to cast.
            boolean layered = shadowed() && bmp.hasAlpha();
            if (layered) openLayer(1f, 0f, false, null);
            if (shadowed()) {
                paint.setStyle(Paint.Style.FILL);
                shapePath.rewind();
                shapePath.addRect(x, y, x + w, y + h, android.graphics.Path.Direction.CW);
                castShadow(shapePath);
            }
            android.graphics.BitmapShader tiles = new android.graphics.BitmapShader(bmp,
                    android.graphics.Shader.TileMode.REPEAT, android.graphics.Shader.TileMode.REPEAT);
            scratch.setScale(tw / bmp.getWidth(), th / bmp.getHeight());
            scratch.postTranslate(x, y);
            tiles.setLocalMatrix(scratch);
            imagePaint.setAlpha(255);
            applyBlend(imagePaint, blend);
            imagePaint.setShader(tiles);
            cv.drawRect(x, y, x + w, y + h, imagePaint);
            imagePaint.setShader(null);
            if (layered) popState();
        }

        /** Replay `nums` (nine numbers a record) and `texts` (one entry per record that carries
         *  text, in order) onto `canvas`. `geom` is the geometry channel with the points of paths
         *  and polygons, or null when they ride the texts channel. `pixels` is how many pixels a
         *  canvas point covers: what a layer drawn aside is made at. */
        void draw(Canvas canvas, double[] nums, String[] texts, double[] geom, float pixels, boolean toPdf) {
            cv = canvas;
            list = nums;
            geometry = geom;
            unit = pixels;
            pdf = toPdf;
            pathCache.turn();
            stopsCache.turn();
            dashCache.turn();
            nodesUsed = 0;
            // Pending records never carry over from the previous draw.
            stylePending = false; fontPending = false; srcPending = false;
            gradient = null;
            stampN = 0;
            // Nor does the graphics state: a list starts with no shadow and the normal mode.
            shColor = 0; shBlur = 0f; shDx = 0f; shDy = 0f;
            blend = 0;
            user.reset();
            depth = 0;
            stampX = 0f; stampY = 0f;
            applyBlend(paint, 0);
            paint.setShader(null);
            int ti = 0;
            for (int i = 0; i + 8 < nums.length; i += 9) {
                int k = (int) nums[i];
                float a = (float) nums[i+1], b = (float) nums[i+2], c = (float) nums[i+3], d = (float) nums[i+4];
                float e = (float) nums[i+5], f = (float) nums[i+6], g = (float) nums[i+7];
                switch (k) {
                    // Prefix records: kept for the drawing record that follows, and cleared by it.
                    case 14: { // set-gradient (f = type): stops ride texts as "offset,aarrggbb …"
                        gradient = stops(ti < texts.length ? texts[ti++] : "");
                        gradType = (int) f;
                        gsx = a; gsy = b; gex = c; gey = d;
                        continue;
                    }
                    case 18: { // stroke style: a cap, b join, c miter, d phase, the dashes on texts
                        sDash = dashes(ti < texts.length ? texts[ti++] : "");
                        sCap = (int) a; sJoin = (int) b; sMiter = c; sPhase = d;
                        stylePending = true;
                        continue;
                    }
                    case 19: { // font for the next text: a weight (0 default), b italic; family on texts
                        fFamily = ti < texts.length ? texts[ti++] : "";
                        fWeight = (int) a;
                        fItalic = b > 0.5f;
                        fontPending = true;
                        continue;
                    }
                    case 20: { // stamp: a = how many places, on the kind-21 records after this one
                        stampFrom = i + 9;
                        stampN = Math.min((int) a, (nums.length - stampFrom) / 9 * 4);
                        continue;
                    }
                    case 21: continue;
                    case 23: { // image source: a,b origin · c,d size, in pixels
                        isx = a; isy = b; isw = c; ish = d;
                        srcPending = true;
                        continue;
                    }
                    // Graphics state.
                    case 8: pushState(cv.save()); continue;
                    case 9: popState(); continue;
                    case 10: {
                        // Packed affine (a,b,c,d,tx,ty) → Android Matrix (row-major 3x3); same
                        // row-vector meaning. Applied within the density-scaled space (dp units).
                        float[] v = affine;
                        v[0] = a; v[1] = c; v[2] = e; v[3] = b; v[4] = d; v[5] = f; v[6] = 0f; v[7] = 0f; v[8] = 1f;
                        scratch.setValues(v);
                        cv.concat(scratch);
                        user.preConcat(scratch);
                        continue;
                    }
                    case 17: { // clip: f names the shape, a..d geometry, e radius or fill rule
                        android.graphics.Path clip = shapePath;
                        clip.rewind();
                        box.set(a, b, a + c, b + d);
                        switch ((int) f) {
                            case 1: clip.addRoundRect(box, e, e, android.graphics.Path.Direction.CW); break;
                            case 2: clip.addOval(box, android.graphics.Path.Direction.CW); break;
                            case 3: clip = cachedPath(nums[i+1], ti < texts.length ? texts[ti++] : "", nums[i+2], nums[i+3], (int) e); break;
                            case 4: clip = cachedPolygon(nums[i+1], ti < texts.length ? texts[ti++] : "", nums[i+2], nums[i+3]); break;
                            default: clip.addRect(box, android.graphics.Path.Direction.CW); break;
                        }
                        // Canvas.clipPath intersects with the current clip, which is the spec's rule.
                        cv.clipPath(clip);
                        continue;
                    }
                    case 24: { // shadow state: a,b offset · c blur, in points · color (clear = none)
                        shDx = a; shDy = b; shBlur = Math.max(0f, c);
                        shColor = (int) (long) nums[i+8];
                        continue;
                    }
                    case 25: { // blend state: a = mode (day_spec::BlendMode::wire); unknown = normal
                        blend = a >= 1f && a < XFERMODES.length ? (int) a : 0;
                        applyBlend(paint, blend);
                        continue;
                    }
                    case 26: { // layer: a opacity · b blur · c mask · d matrix, twenty numbers on texts
                        String t = ti < texts.length ? texts[ti++] : "";
                        openLayer(a, b, c == 1f, d == 1f ? colorMatrix(t) : null);
                        continue;
                    }
                    default: break;
                }
                paint.setColor((int) (long) nums[i+8]);
                switch (k) {
                    case 0: case 2: case 3: pen(true, 0f); builtIn(k, a, b, a + c, b + d, e, f); break;
                    case 1: case 13: case 4: case 5: pen(false, g); builtIn(k, a, b, a + c, b + d, e, f); break;
                    case 6: pen(false, g); builtIn(k, a, b, c, d, 0f, 0f); break;
                    case 7: text(ti < texts.length ? texts[ti++] : "", a, b, e, (int) f); break;
                    case 11: case 12: case 15: case 16: {
                        // Polygons (11 fill, 12 stroke) and paths (15 fill, 16 stroke; f = the fill
                        // rule). The texts entry is consumed either way: that channel is positional,
                        // so a cache hit that skipped it would desynchronize every record after it.
                        String t = ti < texts.length ? texts[ti++] : "";
                        // The key, the offset and the count are whole numbers a float would round,
                        // and two keys rounded to one would share a path: they stay as they came.
                        double key = nums[i+1], from = nums[i+2], n = nums[i+3];
                        pen(k == 11 || k == 15, g);
                        path(k < 15 ? cachedPolygon(key, t, from, n) : cachedPath(key, t, from, n, (int) f));
                        break;
                    }
                    // a,b origin · c,d size · e the BitmapId · f opacity (docs/images.md)
                    case 22: image(DayBridge.bitmapFor((long) nums[i+5]), a, b, c, d, f); break;
                    case 27: tile(DayBridge.bitmapFor((long) nums[i+5]), a, b, c, d, f, g); break;
                    default: break;
                }
                // A prefix record applies to one drawing record.
                if (gradient != null) { gradient = null; paint.setShader(null); }
                stylePending = false; fontPending = false; srcPending = false;
                stampN = 0;
            }
            while (depth > 0) popState();
            cv = null;
            list = NOTHING;
        }

        private static final double[] NOTHING = new double[0];
        private final float[] affine = new float[9];
    }

    /** What a painter decoded and may meet again. Two generations: a lookup moves an entry to the
     *  young one, and {@link #turn}, called before each drawing, drops the old one once the young
     *  holds more than a few hundred. Turning between drawings and never inside one keeps the
     *  whole of a drawing larger than that. */
    private static final class Kept<K, V> {
        private java.util.HashMap<K, V> young = new java.util.HashMap<>(), old = new java.util.HashMap<>();

        void turn() {
            if (young.size() > 512) { old = young; young = new java.util.HashMap<>(); }
        }

        V get(K key) {
            V v = young.get(key);
            if (v == null && (v = old.get(key)) != null) young.put(key, v);
            return v;
        }

        void put(K key, V value) { young.put(key, value); }
    }

    /** A mask layer keeps what is under it by the layer's alpha. */
    private static final android.graphics.PorterDuffXfermode MASK =
            new android.graphics.PorterDuffXfermode(android.graphics.PorterDuff.Mode.DST_IN);

    /** The twenty numbers of a day_spec::ColorMatrix, its constants scaled to the 0..255 this
     *  platform counts them in; null when some are missing. */
    private static float[] colorMatrix(String text) {
        NumberScanner in = new NumberScanner(text);
        float[] m = new float[20];
        for (int i = 0; i < 20; i++) {
            if (!in.skipSpaces() || !in.number()) return null;
            m[i] = (float) in.value * (i % 5 == 4 ? 255f : 1f);
        }
        return m;
    }

    private static Paint filterPaint(float[] colors) {
        Paint p = new Paint();
        p.setColorFilter(new android.graphics.ColorMatrixColorFilter(colors));
        return p;
    }

    /** Whether a color matrix neither reads nor changes alpha. */
    private static boolean keepsAlpha(float[] m) {
        return m[3] == 0f && m[8] == 0f && m[13] == 0f
                && m[15] == 0f && m[16] == 0f && m[17] == 0f && m[18] == 1f && m[19] == 0f;
    }

    /** Blur a bitmap in place, for the canvases with no blur of their own (a software one, and
     *  every one before API 31): three box passes along each axis of the premultiplied pixels,
     *  which is day_spec::blur_premultiplied, whose box widths these are. */
    private static void blurPixels(Bitmap bmp, float sigma) {
        if (sigma <= 0.05f) return;
        int w = bmp.getWidth(), h = bmp.getHeight(), stride = bmp.getRowBytes() / 4;
        int[] px;
        try {
            px = new int[stride * h];
        } catch (OutOfMemoryError e) {
            android.util.Log.w("Day", "no memory to blur a layer of " + w + " x " + h, e);
            return; // drawn sharp, which beats ending the app
        }
        bmp.copyPixelsToBuffer(java.nio.IntBuffer.wrap(px));
        int low = (int) Math.sqrt(4f * sigma * sigma + 1f);
        if (low % 2 == 0) low = Math.max(low, 2) - 1;
        int small = Math.round((12f * sigma * sigma - 3f * low * low - 12f * low - 9f) / (-4f * low - 4f));
        int[] line = new int[Math.max(w, h)];
        for (int y = 0; y < h; y++) boxes(px, y * stride, 1, w, line, low, small);
        for (int x = 0; x < w; x++) boxes(px, x, stride, h, line, low, small);
        bmp.copyPixelsFromBuffer(java.nio.IntBuffer.wrap(px));
    }

    /** The three passes along one row or column: `len` pixels from `start`, `step` apart. Two
     *  channels share an int, sixteen bits each, more than these boxes of under twenty pixels
     *  can fill. */
    private static void boxes(int[] px, int start, int step, int len, int[] line, int low, int small) {
        for (int pass = 0; pass < 3; pass++) {
            int r = low / 2 + (pass < small ? 0 : 1);
            if (r == 0) continue;
            int any = 0;
            for (int i = 0, at = start; i < len; i++, at += step) any |= line[i] = px[at];
            if (any == 0) return; // nothing on this line to spread
            int part = 65536 / (2 * r + 1) + 1, even = 0, odd = 0;
            for (int i = 0; i < Math.min(len, r + 1); i++) {
                even += line[i] & 0x00FF00FF;
                odd += (line[i] >>> 8) & 0x00FF00FF;
            }
            for (int i = 0, at = start; i < len; i++, at += step) {
                px[at] = ((even & 0xFFFF) * part + 32768 >>> 16) | ((even >>> 16) * part + 32768 >>> 16) << 16
                        | ((odd & 0xFFFF) * part + 32768 >>> 16) << 8 | ((odd >>> 16) * part + 32768 >>> 16) << 24;
                if (i + r + 1 < len) {
                    int next = line[i + r + 1];
                    even += next & 0x00FF00FF;
                    odd += (next >>> 8) & 0x00FF00FF;
                }
                if (i >= r) {
                    int last = line[i - r];
                    even -= last & 0x00FF00FF;
                    odd -= (last >>> 8) & 0x00FF00FF;
                }
            }
        }
    }

    /** The BlurMaskFilter radius whose Gaussian has standard deviation `sigma`: Android maps a
     *  radius to sigma = 0.57735 x radius + 0.5. Zero means no filter: a sigma under a
     *  quarter is a hard edge, and from there to a half (the smallest the filter makes) the
     *  smallest radius it accepts. */
    static float blurRadius(float sigma) {
        if (!(sigma >= 0.25f)) return 0f;
        return Math.max(0.01f, (sigma - 0.5f) / 0.57735f);
    }

    /** The Porter-Duff twins of day_spec::BlendMode, by wire number, for the API levels below
     *  29. `MULTIPLY` there is Skia's modulate, which also multiplies the alphas: over a part
     *  of the canvas nothing has drawn on, it draws nothing where the real mode would leave
     *  the source. */
    private static final android.graphics.PorterDuff.Mode[] PORTER_DUFF = {
        null,
        android.graphics.PorterDuff.Mode.MULTIPLY,
        android.graphics.PorterDuff.Mode.SCREEN,
        android.graphics.PorterDuff.Mode.OVERLAY,
        android.graphics.PorterDuff.Mode.DARKEN,
        android.graphics.PorterDuff.Mode.LIGHTEN,
        android.graphics.PorterDuff.Mode.ADD,
        android.graphics.PorterDuff.Mode.DST_OUT,
        // Porter-Duff has none of the last six. These come nearest, and each leaves the source
        // where the canvas is empty; the final two, which take a difference of the colors, have
        // no relative at all and draw as the normal mode.
        android.graphics.PorterDuff.Mode.ADD, // color dodge
        android.graphics.PorterDuff.Mode.DARKEN, // color burn
        android.graphics.PorterDuff.Mode.OVERLAY, // hard light
        android.graphics.PorterDuff.Mode.OVERLAY, // soft light
        null, // difference
        null, // exclusion
    };
    private static final android.graphics.PorterDuffXfermode[] XFERMODES =
            new android.graphics.PorterDuffXfermode[PORTER_DUFF.length];
    static {
        for (int i = 1; i < PORTER_DUFF.length; i++) {
            if (PORTER_DUFF[i] != null) XFERMODES[i] = new android.graphics.PorterDuffXfermode(PORTER_DUFF[i]);
        }
    }

    /** Set `p` to blend by day_spec::BlendMode `mode` (0 normal … 13 exclusion). API 29 has the
     *  W3C modes by name; older levels take the Porter-Duff table. */
    static void applyBlend(Paint p, int mode) {
        if (mode < 0 || mode >= XFERMODES.length) mode = 0;
        if (Build.VERSION.SDK_INT >= 29) Api29.blend(p, mode);
        else p.setXfermode(XFERMODES[mode]);
    }

    /** `android.graphics.BlendMode` arrived with API 29: kept in a class of its own so that
     *  older runtimes never load it. */
    private static final class Api29 {
        private static final android.graphics.BlendMode[] MODES = {
            null,
            android.graphics.BlendMode.MULTIPLY,
            android.graphics.BlendMode.SCREEN,
            android.graphics.BlendMode.OVERLAY,
            android.graphics.BlendMode.DARKEN,
            android.graphics.BlendMode.LIGHTEN,
            android.graphics.BlendMode.PLUS,
            android.graphics.BlendMode.DST_OUT,
            android.graphics.BlendMode.COLOR_DODGE,
            android.graphics.BlendMode.COLOR_BURN,
            android.graphics.BlendMode.HARD_LIGHT,
            android.graphics.BlendMode.SOFT_LIGHT,
            android.graphics.BlendMode.DIFFERENCE,
            android.graphics.BlendMode.EXCLUSION,
        };
        static void blend(Paint p, int mode) {
            p.setBlendMode(MODES[mode]);
        }
    }

    /** `RenderEffect`, the GPU's own blur, arrived with API 31: in a class of its own for the
     *  reason {@link Api29} is. The nodes pass through it as plain objects. */
    private static final class Api31 {
        static Object create() {
            return new android.graphics.RenderNode("day canvas layer");
        }

        /** Make a node an empty picture at this place, in pixels. */
        static void reset(Object node, int left, int top, int width, int height) {
            android.graphics.RenderNode n = (android.graphics.RenderNode) node;
            n.setPosition(left, top, left + width, top + height);
            n.setRenderEffect(null);
            n.setAlpha(1f);
            n.setTranslationX(0f);
            n.setTranslationY(0f);
        }

        static Canvas record(Object node) {
            return ((android.graphics.RenderNode) node).beginRecording();
        }

        /** Draw a recorded layer onto `cv`, which counts in the layer's pixels: blurred by `blur`
         *  (a radius, {@link #blurRadius}), faded, in blend mode `mode` or as a mask (-1). `cast`
         *  is a node to draw its shadow through first, or null for none. */
        static void draw(Canvas cv, Object layer, float blur, float opacity, int mode, Object cast,
                int shadow, float shadowBlur, float dx, float dy) {
            android.graphics.RenderNode picture = (android.graphics.RenderNode) layer;
            picture.endRecording();
            if (blur > 0f) picture.setRenderEffect(blurEffect(blur, null));
            picture.setAlpha(opacity);
            if (cast != null) {
                android.graphics.RenderNode under = (android.graphics.RenderNode) cast;
                Canvas c = under.beginRecording();
                c.translate(-picture.getLeft(), -picture.getTop());
                c.drawRenderNode(picture);
                under.endRecording();
                android.graphics.RenderEffect ink = android.graphics.RenderEffect.createColorFilterEffect(
                        new android.graphics.BlendModeColorFilter(shadow, android.graphics.BlendMode.SRC_IN));
                under.setRenderEffect(shadowBlur > 0f ? blurEffect(shadowBlur, ink) : ink);
                under.setTranslationX(dx);
                under.setTranslationY(dy);
                put(cv, under, mode);
            }
            put(cv, picture, mode);
        }

        private static android.graphics.RenderEffect blurEffect(float radius, android.graphics.RenderEffect of) {
            android.graphics.Shader.TileMode clear = android.graphics.Shader.TileMode.DECAL;
            return of == null ? android.graphics.RenderEffect.createBlurEffect(radius, radius, clear)
                    : android.graphics.RenderEffect.createBlurEffect(radius, radius, of, clear);
        }

        /** A node has no blend mode, so it borrows a layer's. */
        private static void put(Canvas cv, android.graphics.RenderNode node, int mode) {
            if (mode == 0) { cv.drawRenderNode(node); return; }
            Paint p = new Paint();
            if (mode < 0) p.setXfermode(MASK); else applyBlend(p, mode);
            cv.saveLayer(null, p);
            cv.drawRenderNode(node);
            cv.restore();
        }
    }

    /** Parse "M x y L x y Q .. C .. Z" (day_spec::encode_path) into an Android Path.
     *
     *  One pass over the characters with {@link NumberScanner}: `split` plus `Float.parseFloat`
     *  made a substring and a boxed parse of every token, and that, not Skia, was half of a map
     *  tile's export time (docs/canvas.md "Exporting"). A command short of its numbers ends the
     *  parse with what was read, as before. */
    private static android.graphics.Path parsePath(String spec, int rule) {
        android.graphics.Path path = new android.graphics.Path();
        path.setFillType(rule == 1 ? android.graphics.Path.FillType.EVEN_ODD
                                   : android.graphics.Path.FillType.WINDING);
        NumberScanner in = new NumberScanner(spec);
        float[] v = new float[6];
        while (in.skipSpaces()) {
            char op = in.s.charAt(in.pos++);
            int need;
            switch (op) {
                case 'M': case 'L': need = 2; break;
                case 'Q': need = 4; break;
                case 'C': need = 6; break;
                case 'Z': path.close(); continue;
                default: in.skipToken(); continue;
            }
            int got = 0;
            while (got < need && in.skipSpaces() && in.number()) v[got++] = (float) in.value;
            if (got < need) break;
            switch (op) {
                case 'M': path.moveTo(v[0], v[1]); break;
                case 'L': path.lineTo(v[0], v[1]); break;
                case 'Q': path.quadTo(v[0], v[1], v[2], v[3]); break;
                default: path.cubicTo(v[0], v[1], v[2], v[3], v[4], v[5]); break;
            }
        }
        return path;
    }

    /** Build a path from `count` numbers at `offset` in the geometry channel: a command code then
     *  its points, 0 move, 1 line, 2 quad, 3 cubic, 4 close (day_spec::path_numbers). A command
     *  short of its numbers ends the path with what was read. */
    private static android.graphics.Path pathFromNumbers(double[] g, int offset, int count, int rule) {
        android.graphics.Path path = new android.graphics.Path();
        path.setFillType(rule == 1 ? android.graphics.Path.FillType.EVEN_ODD
                                   : android.graphics.Path.FillType.WINDING);
        int i = Math.max(0, offset), end = Math.min(g.length, offset + count);
        while (i < end) {
            int cmd = (int) g[i++];
            switch (cmd) {
                case 0: if (i + 1 >= end) return path; path.moveTo((float) g[i], (float) g[i + 1]); i += 2; break;
                case 1: if (i + 1 >= end) return path; path.lineTo((float) g[i], (float) g[i + 1]); i += 2; break;
                case 2: if (i + 3 >= end) return path;
                        path.quadTo((float) g[i], (float) g[i + 1], (float) g[i + 2], (float) g[i + 3]); i += 4; break;
                case 3: if (i + 5 >= end) return path;
                        path.cubicTo((float) g[i], (float) g[i + 1], (float) g[i + 2], (float) g[i + 3],
                                     (float) g[i + 4], (float) g[i + 5]); i += 6; break;
                case 4: path.close(); break;
                default: return path;
            }
        }
        return path;
    }

    /** A cursor over the texts channel's number syntax (day_spec's `push_wire_num`: an optional
     *  sign, digits, an optional fraction, and, from the general fallback only, an exponent),
     *  reading each number straight off the characters with no substring. */
    static final class NumberScanner {
        final String s;
        int pos = 0;
        /** The last number {@link #number} read. */
        double value;

        NumberScanner(String s) { this.s = s; }

        /** Skip spaces; false at the end of the text. */
        boolean skipSpaces() {
            int n = s.length();
            while (pos < n && s.charAt(pos) == ' ') pos++;
            return pos < n;
        }

        /** Skip to the next space, past a token this reader does not understand. */
        void skipToken() {
            int n = s.length();
            while (pos < n && s.charAt(pos) != ' ') pos++;
        }

        /** Consume `c` if it is next. */
        boolean eat(char c) {
            if (pos < s.length() && s.charAt(pos) == c) { pos++; return true; }
            return false;
        }

        /** Read a number into {@link #value}; false, with the cursor unmoved, when none starts
         *  here. Digits accumulate in a long and the decimal point and exponent are applied once,
         *  which keeps every value the encoder writes exact to float precision. */
        boolean number() {
            int n = s.length(), i = pos;
            boolean neg = false;
            if (i < n && (s.charAt(i) == '-' || s.charAt(i) == '+')) { neg = s.charAt(i) == '-'; i++; }
            long mant = 0;
            int digits = 0, exp = 0;
            boolean any = false;
            for (; i < n; i++) {
                char c = s.charAt(i);
                if (c < '0' || c > '9') break;
                any = true;
                // Past 18 digits a long would overflow; a float never had that precision, so
                // further integer digits only scale the value and further fraction digits drop.
                if (digits < 18) { mant = mant * 10 + (c - '0'); digits++; } else exp++;
            }
            if (i + 1 < n && s.charAt(i) == '.' && s.charAt(i + 1) >= '0' && s.charAt(i + 1) <= '9') {
                for (i++; i < n; i++) {
                    char c = s.charAt(i);
                    if (c < '0' || c > '9') break;
                    any = true;
                    if (digits < 18) { mant = mant * 10 + (c - '0'); digits++; exp--; }
                }
            }
            if (!any) return false;
            if (i < n && (s.charAt(i) == 'e' || s.charAt(i) == 'E')) {
                int j = i + 1;
                boolean eneg = false;
                if (j < n && (s.charAt(j) == '-' || s.charAt(j) == '+')) { eneg = s.charAt(j) == '-'; j++; }
                int e = 0;
                boolean edigits = false;
                for (; j < n && s.charAt(j) >= '0' && s.charAt(j) <= '9'; j++) {
                    e = Math.min(e * 10 + (s.charAt(j) - '0'), 400);
                    edigits = true;
                }
                if (edigits) { exp += eneg ? -e : e; i = j; }
            }
            double v = mant;
            // Exact powers of ten up to 1e22, so "183.472938" divides out to the double the
            // encoder started from; beyond that range the general power is close enough.
            if (exp < 0) v = -exp <= 22 ? v / POW10[-exp] : v * Math.pow(10, exp);
            else if (exp > 0) v = exp <= 22 ? v * POW10[exp] : v * Math.pow(10, exp);
            value = neg ? -v : v;
            pos = i;
            return true;
        }

        private static final double[] POW10 = new double[23];
        static {
            double p = 1;
            for (int i = 0; i < POW10.length; i++) { POW10[i] = p; p *= 10; }
        }
    }
}
