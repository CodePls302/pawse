package io.github.codepls302.pawse;

import android.graphics.SurfaceTexture;
import android.opengl.EGL14;
import android.opengl.EGLConfig;
import android.opengl.EGLContext;
import android.opengl.EGLDisplay;
import android.opengl.EGLSurface;
import android.opengl.GLES30;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;

/**
 * Draws the 3D cover with OpenGL ES: the object with four samples per pixel, then the halo and
 * the shadow around it. Models, uniforms and shaders come from Rust, where the desktop takes
 * them from as well. Everything here belongs to one thread.
 */
final class ArtPainter {
    /** Floats of the uniform block, see {@code layout::GLOBAL_FLOATS}. */
    static final int GLOBALS = 52 + 32 * 8;

    private static final int EGL_OPENGL_ES3_BIT = 0x40;
    private static final int TEXTURE_MAX_ANISOTROPY = 0x84FE, MAX_TEXTURE_MAX_ANISOTROPY = 0x84FF;
    private static final int[] VERTEX = {3, 3, 2, 2, 3};
    private static final int VERTEX_BYTES = 13 * 4;

    private final EGLDisplay display;
    private final EGLConfig config;
    private final EGLContext context;
    private EGLSurface surface = EGL14.EGL_NO_SURFACE;
    private int object, around, vertexArray, emptyArray, vertices, indices, uniforms, cover, style = -1, opaque, all;
    private final int[] frames = new int[2], buffers = new int[2], resolved = new int[1];
    private int size, targets;
    private final ByteBuffer globals = ByteBuffer.allocateDirect(GLOBALS * 4).order(ByteOrder.nativeOrder());

    ArtPainter() {
        display = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY);
        int[] version = new int[2];
        check(EGL14.eglInitialize(display, version, 0, version, 1));
        int[] wanted = {
            EGL14.EGL_RED_SIZE, 8, EGL14.EGL_GREEN_SIZE, 8, EGL14.EGL_BLUE_SIZE, 8, EGL14.EGL_ALPHA_SIZE, 8,
            EGL14.EGL_RENDERABLE_TYPE, EGL_OPENGL_ES3_BIT, EGL14.EGL_NONE,
        };
        EGLConfig[] found = new EGLConfig[1];
        int[] count = new int[1];
        check(EGL14.eglChooseConfig(display, wanted, 0, found, 0, 1, count, 0) && count[0] > 0);
        config = found[0];
        context = EGL14.eglCreateContext(display, config, EGL14.EGL_NO_CONTEXT,
                new int[] {EGL14.EGL_CONTEXT_CLIENT_VERSION, 3, EGL14.EGL_NONE}, 0);
        check(context != EGL14.EGL_NO_CONTEXT);
    }

    private static void check(boolean fine) {
        if (!fine) throw new IllegalStateException("EGL error 0x" + Integer.toHexString(EGL14.eglGetError()));
    }

    /** From now on on this surface. */
    void attach(SurfaceTexture texture, int size) {
        detach();
        texture.setDefaultBufferSize(size, size);
        this.size = size;
        surface = EGL14.eglCreateWindowSurface(display, config, texture, new int[] {EGL14.EGL_NONE}, 0);
        check(surface != EGL14.EGL_NO_SURFACE);
        check(EGL14.eglMakeCurrent(display, surface, surface, context));
        if (object == 0) build();
    }

    boolean attached() {
        return surface != EGL14.EGL_NO_SURFACE;
    }

    void detach() {
        if (!attached()) return;
        hide();
        EGL14.eglMakeCurrent(display, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT);
        EGL14.eglDestroySurface(display, surface);
        surface = EGL14.EGL_NO_SURFACE;
    }

    void close() {
        detach();
        // What was made in it goes with it.
        EGL14.eglDestroyContext(display, context);
        EGL14.eglReleaseThread();
    }

    private void build() {
        object = program(0);
        around = program(2);
        int[] names = new int[3];
        GLES30.glGenVertexArrays(2, names, 0);
        vertexArray = names[0];
        emptyArray = names[1];
        GLES30.glGenBuffers(3, names, 0);
        vertices = names[0];
        indices = names[1];
        uniforms = names[2];
        GLES30.glBindVertexArray(vertexArray);
        GLES30.glBindBuffer(GLES30.GL_ARRAY_BUFFER, vertices);
        GLES30.glBindBuffer(GLES30.GL_ELEMENT_ARRAY_BUFFER, indices);
        for (int i = 0, at = 0; i < VERTEX.length; at += VERTEX[i++] * 4) {
            GLES30.glEnableVertexAttribArray(i);
            GLES30.glVertexAttribPointer(i, VERTEX[i], GLES30.GL_FLOAT, false, VERTEX_BYTES, at);
        }
        GLES30.glBindBuffer(GLES30.GL_UNIFORM_BUFFER, uniforms);
        GLES30.glBufferData(GLES30.GL_UNIFORM_BUFFER, GLOBALS * 4, null, GLES30.GL_DYNAMIC_DRAW);
        GLES30.glBindBufferBase(GLES30.GL_UNIFORM_BUFFER, 0, uniforms);
        // The shader counts rows from the top, which mirrors every triangle.
        GLES30.glFrontFace(GLES30.GL_CW);
        GLES30.glDepthFunc(GLES30.GL_LESS);
        GLES30.glPixelStorei(GLES30.GL_UNPACK_ALIGNMENT, 1);
    }

    private static int program(int first) {
        int program = GLES30.glCreateProgram();
        int[] state = new int[1];
        for (int i = 0; i < 2; i++) {
            int shader = GLES30.glCreateShader(i == 0 ? GLES30.GL_VERTEX_SHADER : GLES30.GL_FRAGMENT_SHADER);
            GLES30.glShaderSource(shader, Native.artShader(first + i));
            GLES30.glCompileShader(shader);
            GLES30.glGetShaderiv(shader, GLES30.GL_COMPILE_STATUS, state, 0);
            if (state[0] == 0) throw new IllegalStateException(GLES30.glGetShaderInfoLog(shader));
            GLES30.glAttachShader(program, shader);
            GLES30.glDeleteShader(shader);
        }
        GLES30.glLinkProgram(program);
        GLES30.glGetProgramiv(program, GLES30.GL_LINK_STATUS, state, 0);
        if (state[0] == 0) throw new IllegalStateException(GLES30.glGetProgramInfoLog(program));
        // Both stages know the same uniforms under names of their own.
        GLES30.glGetProgramiv(program, GLES30.GL_ACTIVE_UNIFORM_BLOCKS, state, 0);
        for (int i = 0; i < state[0]; i++) GLES30.glUniformBlockBinding(program, i, 0);
        return program;
    }

    private static ByteBuffer direct(byte[] bytes) {
        ByteBuffer buffer = ByteBuffer.allocateDirect(bytes.length).order(ByteOrder.nativeOrder());
        buffer.put(bytes).rewind();
        return buffer;
    }

    private void model(int wanted) {
        if (style == wanted) return;
        ByteBuffer model = direct(Native.artModel(wanted));
        opaque = model.getInt();
        all = model.getInt();
        GLES30.glBindVertexArray(vertexArray);
        GLES30.glBufferData(GLES30.GL_ELEMENT_ARRAY_BUFFER, all * 4, model, GLES30.GL_STATIC_DRAW);
        model.position(8 + all * 4);
        GLES30.glBindBuffer(GLES30.GL_ARRAY_BUFFER, vertices);
        GLES30.glBufferData(GLES30.GL_ARRAY_BUFFER, model.remaining(), model, GLES30.GL_STATIC_DRAW);
        style = wanted;
    }

    /** What {@link Native#artCover} made of a picture. */
    void cover(byte[] bytes) {
        if (cover != 0) GLES30.glDeleteTextures(1, new int[] {cover}, 0);
        int[] name = new int[1];
        GLES30.glGenTextures(1, name, 0);
        cover = name[0];
        GLES30.glBindTexture(GLES30.GL_TEXTURE_2D, cover);
        ByteBuffer levels = direct(bytes);
        int side = levels.getInt(), level = 0;
        for (; levels.hasRemaining(); side = Math.max(1, side / 2)) {
            GLES30.glTexImage2D(GLES30.GL_TEXTURE_2D, level++, GLES30.GL_SRGB8_ALPHA8, side, side, 0,
                    GLES30.GL_RGBA, GLES30.GL_UNSIGNED_BYTE, levels);
            levels.position(levels.position() + side * side * 4);
        }
        GLES30.glTexParameteri(GLES30.GL_TEXTURE_2D, GLES30.GL_TEXTURE_MAX_LEVEL, level - 1);
        filter(GLES30.GL_LINEAR_MIPMAP_LINEAR, GLES30.GL_LINEAR);
        if (GLES30.glGetString(GLES30.GL_EXTENSIONS).contains("GL_EXT_texture_filter_anisotropic")) {
            float[] most = new float[1];
            GLES30.glGetFloatv(MAX_TEXTURE_MAX_ANISOTROPY, most, 0);
            GLES30.glTexParameterf(GLES30.GL_TEXTURE_2D, TEXTURE_MAX_ANISOTROPY, Math.min(16, most[0]));
        }
    }

    private static void filter(int shrink, int grow) {
        GLES30.glTexParameteri(GLES30.GL_TEXTURE_2D, GLES30.GL_TEXTURE_MIN_FILTER, shrink);
        GLES30.glTexParameteri(GLES30.GL_TEXTURE_2D, GLES30.GL_TEXTURE_MAG_FILTER, grow);
        GLES30.glTexParameteri(GLES30.GL_TEXTURE_2D, GLES30.GL_TEXTURE_WRAP_S, GLES30.GL_CLAMP_TO_EDGE);
        GLES30.glTexParameteri(GLES30.GL_TEXTURE_2D, GLES30.GL_TEXTURE_WRAP_T, GLES30.GL_CLAMP_TO_EDGE);
    }

    boolean covered() {
        return cover != 0;
    }

    /** Free what is only needed while it is in sight. */
    void hide() {
        if (targets == 0) return;
        GLES30.glDeleteFramebuffers(2, frames, 0);
        GLES30.glDeleteRenderbuffers(2, buffers, 0);
        GLES30.glDeleteTextures(1, resolved, 0);
        targets = 0;
    }

    private void prepare() {
        if (targets == size) return;
        hide();
        GLES30.glGenFramebuffers(2, frames, 0);
        GLES30.glGenRenderbuffers(2, buffers, 0);
        GLES30.glGenTextures(1, resolved, 0);
        GLES30.glBindFramebuffer(GLES30.GL_FRAMEBUFFER, frames[0]);
        int[] formats = {GLES30.GL_SRGB8_ALPHA8, GLES30.GL_DEPTH_COMPONENT24};
        int[] places = {GLES30.GL_COLOR_ATTACHMENT0, GLES30.GL_DEPTH_ATTACHMENT};
        for (int i = 0; i < 2; i++) {
            GLES30.glBindRenderbuffer(GLES30.GL_RENDERBUFFER, buffers[i]);
            GLES30.glRenderbufferStorageMultisample(GLES30.GL_RENDERBUFFER, 4, formats[i], size, size);
            GLES30.glFramebufferRenderbuffer(GLES30.GL_FRAMEBUFFER, places[i], GLES30.GL_RENDERBUFFER, buffers[i]);
        }
        whole();
        GLES30.glBindTexture(GLES30.GL_TEXTURE_2D, resolved[0]);
        GLES30.glTexStorage2D(GLES30.GL_TEXTURE_2D, 1, GLES30.GL_SRGB8_ALPHA8, size, size);
        filter(GLES30.GL_NEAREST, GLES30.GL_NEAREST);
        GLES30.glBindFramebuffer(GLES30.GL_FRAMEBUFFER, frames[1]);
        GLES30.glFramebufferTexture2D(GLES30.GL_FRAMEBUFFER, GLES30.GL_COLOR_ATTACHMENT0, GLES30.GL_TEXTURE_2D,
                resolved[0], 0);
        whole();
        targets = size;
    }

    private static void whole() {
        int state = GLES30.glCheckFramebufferStatus(GLES30.GL_FRAMEBUFFER);
        if (state != GLES30.GL_FRAMEBUFFER_COMPLETE) throw new IllegalStateException("framebuffer 0x" + Integer.toHexString(state));
    }

    void draw(int style, float[] scene) {
        model(style);
        prepare();
        globals.clear();
        globals.asFloatBuffer().put(scene);
        GLES30.glBufferSubData(GLES30.GL_UNIFORM_BUFFER, 0, GLOBALS * 4, globals);

        GLES30.glBindFramebuffer(GLES30.GL_FRAMEBUFFER, frames[0]);
        GLES30.glViewport(0, 0, size, size);
        GLES30.glEnable(GLES30.GL_DEPTH_TEST);
        GLES30.glEnable(GLES30.GL_CULL_FACE);
        GLES30.glDisable(GLES30.GL_BLEND);
        GLES30.glDepthMask(true);
        GLES30.glClearColor(0, 0, 0, 0);
        GLES30.glClear(GLES30.GL_COLOR_BUFFER_BIT | GLES30.GL_DEPTH_BUFFER_BIT);
        GLES30.glUseProgram(object);
        GLES30.glBindTexture(GLES30.GL_TEXTURE_2D, cover);
        GLES30.glBindVertexArray(vertexArray);
        GLES30.glCullFace(GLES30.GL_BACK);
        GLES30.glDrawElements(GLES30.GL_TRIANGLES, opaque, GLES30.GL_UNSIGNED_INT, 0);
        if (all > opaque) {
            GLES30.glEnable(GLES30.GL_BLEND);
            GLES30.glBlendFunc(GLES30.GL_ONE, GLES30.GL_ONE_MINUS_SRC_ALPHA);
            GLES30.glDepthMask(false);
            // Inner walls first, so the outer gloss lands on top of them.
            for (int side : new int[] {GLES30.GL_FRONT, GLES30.GL_BACK}) {
                GLES30.glCullFace(side);
                GLES30.glDrawElements(GLES30.GL_TRIANGLES, all - opaque, GLES30.GL_UNSIGNED_INT, opaque * 4);
            }
        }
        GLES30.glBindFramebuffer(GLES30.GL_DRAW_FRAMEBUFFER, frames[1]);
        GLES30.glBlitFramebuffer(0, 0, size, size, 0, 0, size, size, GLES30.GL_COLOR_BUFFER_BIT, GLES30.GL_NEAREST);
        // Never leaves the tile memory of chips that have some.
        GLES30.glInvalidateFramebuffer(GLES30.GL_READ_FRAMEBUFFER, 2,
                new int[] {GLES30.GL_COLOR_ATTACHMENT0, GLES30.GL_DEPTH_ATTACHMENT}, 0);

        GLES30.glBindFramebuffer(GLES30.GL_FRAMEBUFFER, 0);
        GLES30.glDisable(GLES30.GL_DEPTH_TEST);
        GLES30.glDisable(GLES30.GL_CULL_FACE);
        GLES30.glClear(GLES30.GL_COLOR_BUFFER_BIT);
        // The shader leaves the colour whole, Android wants it multiplied by its alpha.
        GLES30.glEnable(GLES30.GL_BLEND);
        GLES30.glBlendFuncSeparate(GLES30.GL_SRC_ALPHA, GLES30.GL_ZERO, GLES30.GL_ONE, GLES30.GL_ZERO);
        GLES30.glUseProgram(around);
        GLES30.glBindTexture(GLES30.GL_TEXTURE_2D, resolved[0]);
        GLES30.glBindVertexArray(emptyArray);
        GLES30.glDrawArrays(GLES30.GL_TRIANGLES, 0, 3);
        check(EGL14.eglSwapBuffers(display, surface));
        int error = GLES30.glGetError();
        if (error != GLES30.GL_NO_ERROR) throw new IllegalStateException("OpenGL error 0x" + Integer.toHexString(error));
        // Not for the picture but to know how long it took.
        GLES30.glFinish();
    }
}
