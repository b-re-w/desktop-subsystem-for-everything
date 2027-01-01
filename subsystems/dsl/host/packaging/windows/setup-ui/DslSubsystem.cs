namespace Dsx.Setup
{
    using System;
    using System.Collections.Generic;
    using System.Diagnostics;
    using System.IO;
    using System.Windows.Media;
    using WixToolset.BootstrapperApplicationApi;

    internal static class Program
    {
        /// <summary>
        /// Burn starts this process and talks to it over a pipe; Run returns when the engine
        /// is done with the application.
        /// </summary>
        private static int Main()
        {
            ManagedBootstrapperApplication.Run(new SetupApplication(new DslSubsystem()));
            return 0;
        }
    }

    /// <summary>What this setup is called where no user reads it: every name here is one that something
    /// else knows it by.</summary>
    internal static class Names
    {
        /// <summary>The setup program, in its log lines and to UI Automation.</summary>
        internal const string Setup = "DslSetup";

        /// <summary>The package's id in bundle.wxs.</summary>
        internal const string PackageId = "DslPackage";

        /// <summary>The bundle's variable, which the package has as a property.</summary>
        internal const string VirtualizationVariable = "DSL_ENABLE_VIRTUALIZATION";
    }

    /// <summary>What DSL's setup does that no other subsystem's does: the notice of WinFsp, the user's
    /// distributions, and Ubuntu after a first installation without the settings app.</summary>
    internal sealed class DslSubsystem : Subsystem
    {
        /// <summary>One copy of the programs for every user of the computer.</summary>
        internal override string ProgramFolder =>
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "DSL");

        /// <summary>The folder of this user's distributions.</summary>
        private static string DistributionsFolder =>
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "DSL", "distros");

        internal override string InstallText => Text.InstallText;

        internal override double ExtraHeight => 64;

        internal override LinkedText Notice => new LinkedText
        {
            Before = Text.WinFspBefore,
            Link = Text.WinFspNotice,
            Url = Text.WinFspUrl,
        };

        internal override string MaintenanceNote => string.Format(Text.DistributionsStay, DistributionsFolder);

        /// <summary>Whether to end a distribution that is slow to shut down. Without a user the package decides
        /// it itself.</summary>
        internal override string PackageQuestion => Text.EndNow;

        /// <summary>`dsl update` runs setup with its progress alone, and says with this variable that an update
        /// which failed is to say so.</summary>
        internal override bool SaysWhyPassiveFailed => this.Setup.ReadVariable("DSL_SHOW_FAILURE") == "1";

        /// <summary>DSX's settings app, which some packages do not have.</summary>
        internal override string SettingsProgram
        {
            get
            {
                var program = Path.Combine(this.ProgramFolder, "settings", "DsxSettings.exe");
                return File.Exists(program) ? program : null;
            }
        }

        internal override string SuccessText(LaunchAction action) =>
            action == LaunchAction.Uninstall ? string.Format(Text.UninstalledText, DistributionsFolder)
            : action == LaunchAction.Repair ? (this.HasDistribution() ? Text.ReadyText : Text.NoDistributionText)
            : this.Setup.SettingsOpening == SettingsOpening.Now ? Text.SettingsNext
            : this.Setup.SettingsOpening == SettingsOpening.AfterRestart ? Text.SettingsAfterRestart
            : Text.ReadyText;

        /// <summary>The settings app asks which distribution to have. Without it, setup installs the default
        /// one.</summary>
        internal override FollowUp FollowUp() =>
            this.Setup.SettingsOpening == SettingsOpening.Never && !this.HasDistribution()
                ? new UbuntuInstallation(this.Setup, Path.Combine(this.ProgramFolder, "dsl.exe"))
                : null;

        /// <summary>Whether this user has a distribution: DSL's list of them has a line.</summary>
        private bool HasDistribution()
        {
            try
            {
                var list = Path.Combine(Path.GetDirectoryName(DistributionsFolder), "installed");
                return File.Exists(list) && File.ReadAllText(list).Trim().Length > 0;
            }
            catch (Exception e)
            {
                this.Setup.Log("could not read the list of distributions: " + e.Message);
                return true;
            }
        }
    }

    /// <summary>Has DSL install its default distribution for the user, whom setup runs as.</summary>
    internal sealed class UbuntuInstallation : FollowUp
    {
        private readonly SetupApplication setup;
        private readonly string dsl;
        private Process command;
        private volatile bool cancelled;

        internal UbuntuInstallation(SetupApplication setup, string dsl)
        {
            this.setup = setup;
            this.dsl = dsl;
        }

        internal override string Title => Text.ProgressUbuntu;

        internal override string Detail => Text.ProgressUbuntuDetail;

        internal override void Start(Action<FollowUpResult> done)
        {
            try
            {
                var install = new Process
                {
                    StartInfo = new ProcessStartInfo(this.dsl, "install")
                    {
                        UseShellExecute = false,
                        CreateNoWindow = true,
                        RedirectStandardError = true,
                    },
                    EnableRaisingEvents = true,
                };
                var said = new System.Text.StringBuilder();
                install.ErrorDataReceived += (sender, e) => said.AppendLine(e.Data);
                install.Exited += (sender, e) =>
                {
                    // It also waits until all that was said is read.
                    install.WaitForExit();
                    int code = install.ExitCode;
                    this.setup.Log("dsl install ended with " + code + ": " + said.ToString().Trim());
                    done(this.Result(code == 0, said.ToString()));
                };
                install.Start();
                this.command = install;
                install.BeginErrorReadLine();
            }
            catch (Exception e)
            {
                done(this.Result(false, e.Message));
            }
        }

        internal override void Cancel()
        {
            this.cancelled = true;
            try
            {
                this.command?.Kill();
            }
            catch (InvalidOperationException)
            {
                // It has ended, and says so next.
            }
        }

        private FollowUpResult Result(bool installed, string said)
        {
            if (installed)
            {
                return new FollowUpResult
                {
                    Succeeded = true,
                    Title = Text.UbuntuReady,
                    Text = Text.ReadyText,
                    OpenButton = Text.OpenUbuntuButton,
                    Open = this.OpenUbuntu,
                };
            }

            return new FollowUpResult
            {
                Title = this.cancelled ? Text.SuccessInstall : Text.UbuntuFailed,
                Text = this.cancelled || string.IsNullOrWhiteSpace(said)
                    ? Text.NoDistributionText
                    : said.Trim() + "\n" + Text.NoDistributionText,
            };
        }

        /// <summary>Opens a shell in Ubuntu, in a window of the user's terminal.</summary>
        private void OpenUbuntu()
        {
            try
            {
                Process.Start(new ProcessStartInfo(this.dsl, "shell --cd ~")
                {
                    UseShellExecute = true,
                    WorkingDirectory = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
                })?.Dispose();
            }
            catch (Exception e)
            {
                this.setup.Log("could not open Ubuntu: " + e.Message);
            }
        }
    }

    /// <summary>DSL's orange in the light and the dark theme: the main button, the progress bar, the badge of a
    /// finished installation, and the links.</summary>
    internal static class Accent
    {
        internal static readonly Dictionary<string, Color> Light = new Dictionary<string, Color>
        {
            ["Accent"] = Palette.Rgb(0xA8, 0x4F, 0x17),
            ["AccentHover"] = Palette.Argb(0xE6, 0xA8, 0x4F, 0x17),
            ["AccentPressed"] = Palette.Argb(0xCC, 0xA8, 0x4F, 0x17),
            ["AccentText"] = Colors.White,
            ["AccentTextPressed"] = Palette.Argb(0xB3, 0xFF, 0xFF, 0xFF),
            ["Link"] = Palette.Rgb(0x9A, 0x45, 0x12),
            ["LinkHover"] = Palette.Rgb(0x75, 0x34, 0x10),
        };

        internal static readonly Dictionary<string, Color> Dark = new Dictionary<string, Color>
        {
            ["Accent"] = Palette.Rgb(0xFF, 0xA2, 0x4D),
            ["AccentHover"] = Palette.Argb(0xE6, 0xFF, 0xA2, 0x4D),
            ["AccentPressed"] = Palette.Argb(0xCC, 0xFF, 0xA2, 0x4D),
            ["AccentText"] = Palette.Rgb(0x3A, 0x1A, 0x05),
            ["AccentTextPressed"] = Palette.Argb(0xCC, 0x3A, 0x1A, 0x05),
            ["Link"] = Palette.Rgb(0xFF, 0xB3, 0x66),
            ["LinkHover"] = Palette.Rgb(0xFF, 0xCC, 0x99),
        };
    }
}
