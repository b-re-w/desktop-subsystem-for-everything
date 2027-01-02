package org.thisisthepy.dsl;

import android.app.Activity;
import android.os.Build;
import android.os.Bundle;
import android.util.Log;
import android.widget.ScrollView;
import android.widget.TextView;
import java.io.BufferedReader;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;

/**
 * Starts DSL's kernel as a program of this app, and shows and logs what it says.
 *
 * <p>Android runs a program of an app only from the folder the installer put the app's libraries in, so the
 * kernel's program, the one of a guest process and the kernel itself are there under the names of libraries.
 */
public final class StartActivity extends Activity {
    private static final String TAG = "DSL";
    /** Android may make the activity again while the app goes on. The kernel is started once. */
    private static boolean started;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        TextView text = new TextView(this);
        ScrollView view = new ScrollView(this);
        view.addView(text);
        setContentView(view);
        if (started) {
            return;
        }
        started = true;
        new Thread(() -> start(text), "kernel's words").start();
    }

    private void say(TextView text, String line) {
        Log.i(TAG, line);
        runOnUiThread(() -> text.append(line + "\n"));
    }

    private void start(TextView text) {
        say(text, "Linux " + System.getProperty("os.version") + ", API " + Build.VERSION.SDK_INT);
        say(text, "the app: " + about("self"));
        try {
            File libraries = new File(getApplicationInfo().nativeLibraryDir);
            File files = new File(getFilesDir(), "dsl-first-files.cpio");
            try (InputStream in = getAssets().open(files.getName())) {
                Files.copy(in, files.toPath(), StandardCopyOption.REPLACE_EXISTING);
            }
            Process kernel = new ProcessBuilder(
                    new File(libraries, "libdsl-kernel.so").getPath(),
                    "--guest-program", new File(libraries, "libdsl-process.so").getPath(),
                    "--memory", "512",
                    "--first-files", files.getPath(),
                    new File(libraries, "libdsl-vmlinux.so").getPath(),
                    "console=hvc0 loglevel=7 panic=-1")
                    .redirectErrorStream(true)
                    .start();
            // Nobody presses the guest's keys.
            kernel.getOutputStream().close();
            boolean told = false;
            try (BufferedReader said = new BufferedReader(
                    new InputStreamReader(kernel.getInputStream(), StandardCharsets.UTF_8))) {
                for (String line; (line = said.readLine()) != null; ) {
                    say(text, line);
                    if (!told) {
                        told = true;
                        sayPrograms(text);
                    }
                }
            }
            say(text, "the kernel's process ended with " + kernel.waitFor());
        } catch (IOException | InterruptedException why) {
            say(text, "the kernel's process could not be run: " + why);
        }
    }

    /** What Android has the programs under that this app started. It shows an app no others. */
    private void sayPrograms(TextView text) {
        String[] all = new File("/proc").list((folder, name) -> name.matches("[0-9]+"));
        for (String process : all == null ? new String[0] : all) {
            if (read(process, "cmdline").contains("libdsl-kernel.so")) {
                say(text, "the kernel's process: " + about(process));
            }
        }
    }

    private static String about(String process) {
        StringBuilder about = new StringBuilder(read(process, "attr/current").replace("\0", "").trim());
        for (String line : read(process, "status").split("\n")) {
            if (line.startsWith("Uid:") || line.startsWith("Seccomp:")) {
                about.append(", ").append(line.replaceAll("\\s+", " "));
            }
        }
        return about.toString();
    }

    private static String read(String process, String file) {
        try (FileInputStream in = new FileInputStream("/proc/" + process + "/" + file)) {
            return new String(in.readAllBytes(), StandardCharsets.UTF_8);
        } catch (IOException gone) {
            return "";
        }
    }
}
