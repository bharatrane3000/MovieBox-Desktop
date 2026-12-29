using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Threading.Tasks;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

namespace MovieBoxDesktop;

public sealed class MainForm : Form
{
    private readonly WebView2 _webView;
    private readonly Panel _sitePanel;
    private readonly Panel _siteToolbar;
    private readonly WebView2 _siteWebView;
    private readonly Label _siteTitleLabel;
    private readonly Label _adBlockLabel;
    private readonly Label _loadingLabel;
    private CoreWebView2Environment? _webViewEnv;
    private bool _siteReady;
    private int _blockedAdCount;
    private string _currentSiteHomeUrl = "https://hdplay4u.net/";
    private bool _inFullscreen;
    private FormBorderStyle _savedBorderStyle = FormBorderStyle.Sizable;
    private FormWindowState _savedWindowState = FormWindowState.Normal;
    private Process? _backendProcess;

    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int attrValue, int attrSize);

    public MainForm()
    {
        Text = "MultiCinema";
        Width = 1320;
        Height = 840;
        MinimumSize = new Size(960, 620);
        StartPosition = FormStartPosition.CenterScreen;
        BackColor = Color.FromArgb(9, 12, 18);
        ForeColor = Color.FromArgb(243, 245, 249);

        var iconPath = Path.Combine(AppContext.BaseDirectory, "assets", "moviebox.ico");
        if (File.Exists(iconPath))
        {
            Icon = new Icon(iconPath);
        }
        else
        {
            try { Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath); } catch { }
        }

        _loadingLabel = new Label
        {
            Text = "Starting MultiCinema...",
            Dock = DockStyle.Fill,
            TextAlign = ContentAlignment.MiddleCenter,
            Font = new Font("Segoe UI Variable", 14f, FontStyle.Regular),
            ForeColor = Color.FromArgb(152, 162, 179),
            BackColor = Color.FromArgb(9, 12, 18),
        };

        _webView = new WebView2
        {
            Dock = DockStyle.Fill,
            DefaultBackgroundColor = Color.FromArgb(9, 12, 18),
            Visible = false,
        };

        _siteTitleLabel = new Label
        {
            Text = "HDPlay4u",
            Dock = DockStyle.Fill,
            TextAlign = ContentAlignment.MiddleLeft,
            Padding = new Padding(10, 0, 10, 0),
            Font = new Font("Segoe UI Variable", 9.5f, FontStyle.Regular),
            ForeColor = Color.FromArgb(186, 196, 214),
            AutoEllipsis = true,
        };

        _adBlockLabel = new Label
        {
            Text = "🛡 AdBlock On (0 blocked)",
            Dock = DockStyle.Right,
            AutoSize = true,
            TextAlign = ContentAlignment.MiddleRight,
            Padding = new Padding(10, 6, 8, 0),
            Font = new Font("Segoe UI Variable", 9f, FontStyle.Bold),
            ForeColor = Color.FromArgb(74, 222, 128),
        };

        _siteToolbar = new Panel
        {
            Dock = DockStyle.Top,
            Height = 44,
            BackColor = Color.FromArgb(15, 20, 32),
            Padding = new Padding(10, 6, 10, 6),
        };

        var backToAppBtn = CreateToolbarButton("← Back to MultiCinema", (_, _) => CloseInAppSite(), accent: true);
        var navBackBtn = CreateToolbarButton("‹", (_, _) => {
            var c = _siteWebView.CoreWebView2;
            if (_siteReady && c is not null && c.CanGoBack) c.GoBack();
        }, width: 36);
        var homeBtn = CreateToolbarButton("⌂ Home", (_, _) => {
            var c = _siteWebView.CoreWebView2;
            if (_siteReady && c is not null) c.Navigate(_currentSiteHomeUrl);
        });
        var reloadBtn = CreateToolbarButton("↻ Reload", (_, _) => {
            var c = _siteWebView.CoreWebView2;
            if (_siteReady && c is not null) c.Reload();
        });

        _siteToolbar.Controls.Add(_siteTitleLabel);
        _siteToolbar.Controls.Add(_adBlockLabel);
        _siteToolbar.Controls.Add(reloadBtn);
        _siteToolbar.Controls.Add(homeBtn);
        _siteToolbar.Controls.Add(navBackBtn);
        _siteToolbar.Controls.Add(backToAppBtn);

        _siteWebView = new WebView2
        {
            Dock = DockStyle.Fill,
            DefaultBackgroundColor = Color.FromArgb(9, 12, 18),
        };

        _sitePanel = new Panel
        {
            Dock = DockStyle.Fill,
            BackColor = Color.FromArgb(9, 12, 18),
            Visible = false,
        };
        _sitePanel.Controls.Add(_siteWebView);
        _sitePanel.Controls.Add(_siteToolbar);

        Controls.Add(_sitePanel);
        Controls.Add(_webView);
        Controls.Add(_loadingLabel);

        Load += OnLoadAsync;
        FormClosed += (_, _) => StopBackend();
    }

    private static Button CreateToolbarButton(string text, EventHandler onClick, bool accent = false, int width = 0)
    {
        var btn = new Button
        {
            Text = text,
            Dock = DockStyle.Left,
            AutoSize = width <= 0,
            AutoSizeMode = AutoSizeMode.GrowAndShrink,
            MinimumSize = width > 0 ? new Size(width, 30) : new Size(0, 30),
            Height = 30,
            FlatStyle = FlatStyle.Flat,
            BackColor = accent ? Color.FromArgb(229, 9, 20) : Color.FromArgb(28, 36, 54),
            ForeColor = Color.FromArgb(245, 247, 250),
            Font = new Font("Segoe UI Variable", 9.5f, accent ? FontStyle.Bold : FontStyle.Regular),
            Cursor = Cursors.Hand,
            Margin = new Padding(0, 0, 8, 0),
            Padding = new Padding(10, 0, 10, 0),
        };
        btn.FlatAppearance.BorderSize = 0;
        btn.Click += onClick;
        return btn;
    }

    protected override void OnHandleCreated(EventArgs e)
    {
        base.OnHandleCreated(e);
        EnableDarkTitleBar();
    }

    private void EnableDarkTitleBar()
    {
        try
        {
            int useDark = 1;
            if (DwmSetWindowAttribute(Handle, 20, ref useDark, sizeof(int)) != 0)
            {
                DwmSetWindowAttribute(Handle, 19, ref useDark, sizeof(int));
            }
        }
        catch
        {
        }
    }

    private static readonly string[] AdHostSuffixes =
    [
        "googletagmanager.com",
        "google-analytics.com",
        "doubleclick.net",
        "googlesyndication.com",
        "googleadservices.com",
        "cloudflareinsights.com",
        "popads.net",
        "popcash.net",
        "acscdn.com",
        "adsterra.com",
        "effectivegatecpm.com",
        "profitablegatecpm.com",
        "highperformanceformat.com",
        "onclickalgo.com",
        "monetag.com",
        "alwingulla.com",
        "tsyndicate.com",
        "exoclick.com",
        "juicyads.com",
        "hilltopads.net",
        "adtng.com",
        "pemsrv.com",
        "realsrv.com",
        "trafficjunky.net",
        "histats.com",
        "amung.us",
        "propellerads.com",
        "s0-greate.net",
        "greate.net",
    ];

    private static readonly string[] AllowedTopLevelHosts =
    [
        "hdplay4u.net",
        "helloanime.in",
        "helloanime.cc.cd",
        "helloanime.ccwu.cc",
        "helloanime.us.ci",
        "blakitehindifandubbed.blogspot.com",
    ];

    private static readonly string[] AllowedEmbedHosts =
    [
        "hdplay4u.net",
        "helloanime.in",
        "helloanime.cc.cd",
        "helloanime.ccwu.cc",
        "helloanime.us.ci",
        "blakitehindifandubbed.blogspot.com",
        "blakiteapi.xyz",
        "rubyvidhub.com",
    ];

    private static readonly string[] AllowedScriptHosts =
    [
        "cdn.jsdelivr.net",
        "cdnjs.cloudflare.com",
        "ajax.googleapis.com",
        "www.blogger.com",
        "apis.google.com",
    ];

    private static bool HostMatchesAny(string host, string[] suffixes)
    {
        foreach (var suffix in suffixes)
        {
            if (HostMatchesSuffix(host, suffix))
                return true;
        }
        return false;
    }

    private static bool HostMatchesSuffix(string host, string suffix)
    {
        return host.Equals(suffix, StringComparison.OrdinalIgnoreCase)
            || host.EndsWith("." + suffix, StringComparison.OrdinalIgnoreCase);
    }

    private static bool IsAllowedInAppSite(Uri uri)
    {
        return uri.Scheme == Uri.UriSchemeHttps && HostMatchesAny(uri.Host, AllowedTopLevelHosts);
    }

    private static bool ShouldBlockSiteResource(Uri uri, CoreWebView2WebResourceContext context)
    {
        var host = uri.Host;
        if (string.IsNullOrEmpty(host))
            return false;

        if (HostMatchesAny(host, AdHostSuffixes))
            return true;

        if (HostMatchesSuffix(host, "cloudfront.net")
            && (uri.Query.Contains("lzcod=", StringComparison.OrdinalIgnoreCase)
                || context == CoreWebView2WebResourceContext.Script))
        {
            return true;
        }

        bool isAllowedEmbed = HostMatchesAny(host, AllowedEmbedHosts);
        if (context == CoreWebView2WebResourceContext.Script)
        {
            return !isAllowedEmbed && !HostMatchesAny(host, AllowedScriptHosts);
        }

        if (context == CoreWebView2WebResourceContext.Document)
        {
            return !isAllowedEmbed && !uri.AbsoluteUri.Equals("about:blank", StringComparison.OrdinalIgnoreCase);
        }

        return false;
    }

    private async Task OpenInAppSiteAsync(Uri uri)
    {
        try
        {
            if (!_siteReady)
            {
                if (_webViewEnv is not null)
                {
                    await _siteWebView.EnsureCoreWebView2Async(_webViewEnv);
                }
                else
                {
                    await _siteWebView.EnsureCoreWebView2Async();
                }

                var core = _siteWebView.CoreWebView2;
                core.Settings.IsStatusBarEnabled = false;
                core.Settings.AreDefaultContextMenusEnabled = true;

                core.AddWebResourceRequestedFilter("*", CoreWebView2WebResourceContext.All);
                core.WebResourceRequested += (_, args) =>
                {
                    if (!Uri.TryCreate(args.Request.Uri, UriKind.Absolute, out var reqUri))
                        return;
                    if (!ShouldBlockSiteResource(reqUri, args.ResourceContext))
                        return;

                    var contentType = args.ResourceContext == CoreWebView2WebResourceContext.Script
                        ? "application/javascript; charset=utf-8"
                        : args.ResourceContext == CoreWebView2WebResourceContext.Document
                        ? "text/html; charset=utf-8"
                        : "text/plain; charset=utf-8";
                    args.Response = core.Environment.CreateWebResourceResponse(
                        Stream.Null,
                        200,
                        "OK",
                        $"Content-Type: {contentType}"
                    );
                    _blockedAdCount++;
                    _adBlockLabel.Text = $"🛡 AdBlock On ({_blockedAdCount} blocked)";
                };

                core.NavigationStarting += (_, args) =>
                {
                    if (string.Equals(args.Uri, "about:blank", StringComparison.OrdinalIgnoreCase))
                        return;
                    if (!Uri.TryCreate(args.Uri, UriKind.Absolute, out var navUri) || !IsAllowedInAppSite(navUri))
                    {
                        args.Cancel = true;
                        _blockedAdCount++;
                        _adBlockLabel.Text = $"🛡 AdBlock On ({_blockedAdCount} blocked)";
                    }
                };

                core.NewWindowRequested += (_, args) =>
                {
                    args.Handled = true;
                    if (Uri.TryCreate(args.Uri, UriKind.Absolute, out var target) && IsAllowedInAppSite(target))
                    {
                        core.Navigate(target.AbsoluteUri);
                    }
                    else
                    {
                        _blockedAdCount++;
                        _adBlockLabel.Text = $"🛡 AdBlock On ({_blockedAdCount} blocked)";
                    }
                };

                core.DocumentTitleChanged += (_, _) =>
                {
                    var title = core.DocumentTitle;
                    _siteTitleLabel.Text = string.IsNullOrWhiteSpace(title) ? "HDPlay4u" : title;
                };

                core.ContainsFullScreenElementChanged += (_, _) =>
                {
                    SetFullscreen(core.ContainsFullScreenElement);
                };

                _siteReady = true;
            }

            _currentSiteHomeUrl = $"https://{uri.Host}/";
            _siteTitleLabel.Text = uri.Host;
            _blockedAdCount = 0;
            _adBlockLabel.Text = "🛡 AdBlock On (0 blocked)";
            _sitePanel.Visible = true;
            _sitePanel.BringToFront();
            _siteWebView.CoreWebView2?.Navigate(uri.AbsoluteUri);
        }
        catch (Exception ex)
        {
            CloseInAppSite();
            MessageBox.Show(this, $"Could not open in-app view:\n{ex.Message}", "MultiCinema", MessageBoxButtons.OK, MessageBoxIcon.Warning);
        }
    }

    private void CloseInAppSite()
    {
        SetFullscreen(false);
        _sitePanel.Visible = false;
        _webView.BringToFront();
        if (_siteReady)
        {
            try { _siteWebView.CoreWebView2.Navigate("about:blank"); } catch { }
        }
    }

    private void SetFullscreen(bool enable)
    {
        if (enable == _inFullscreen)
            return;
        _inFullscreen = enable;
        if (enable)
        {
            _savedBorderStyle = FormBorderStyle;
            _savedWindowState = WindowState;
            _siteToolbar.Visible = false;
            FormBorderStyle = FormBorderStyle.None;
            WindowState = FormWindowState.Maximized;
        }
        else
        {
            _siteToolbar.Visible = true;
            FormBorderStyle = _savedBorderStyle;
            WindowState = _savedWindowState;
        }
    }

    private async void OnLoadAsync(object? sender, EventArgs e)
    {
        try
        {
            var serverUrl = await StartBackendAsync();
            var userDataDir = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "MovieBox-Desktop",
                "WebView2"
            );
            Directory.CreateDirectory(userDataDir);

            var env = await CoreWebView2Environment.CreateAsync(null, userDataDir);
            _webViewEnv = env;
            await _webView.EnsureCoreWebView2Async(env);

            _webView.CoreWebView2.Settings.IsStatusBarEnabled = false;
            _webView.CoreWebView2.Settings.AreDefaultContextMenusEnabled = true;
            _webView.CoreWebView2.WebMessageReceived += OnWebMessageReceived;
            _webView.CoreWebView2.NavigationCompleted += (_, args) =>
            {
                if (args.IsSuccess)
                {
                    _webView.Visible = true;
                    _loadingLabel.Visible = false;
                }
            };

            _webView.Source = new Uri(serverUrl);
        }
        catch (Exception ex)
        {
            _loadingLabel.Text = $"Failed to start MultiCinema:\n{ex.Message}";
            MessageBox.Show(this, ex.Message, "MultiCinema Startup Error", MessageBoxButtons.OK, MessageBoxIcon.Error);
        }
    }

    private void OnWebMessageReceived(object? sender, CoreWebView2WebMessageReceivedEventArgs e)
    {
        try
        {
            using var doc = JsonDocument.Parse(e.WebMessageAsJson);
            if (!doc.RootElement.TryGetProperty("type", out var typeProp))
                return;

            if (typeProp.GetString() == "open_site")
            {
                var urlStr = doc.RootElement.TryGetProperty("url", out var urlProp)
                    ? urlProp.GetString()
                    : null;
                if (!string.IsNullOrWhiteSpace(urlStr)
                    && Uri.TryCreate(urlStr, UriKind.Absolute, out var uri)
                    && IsAllowedInAppSite(uri))
                {
                    BeginInvoke(async () => await OpenInAppSiteAsync(uri));
                }
                return;
            }

            if (typeProp.GetString() == "browse_folder")
            {
                var initial = doc.RootElement.TryGetProperty("current", out var curProp)
                    ? curProp.GetString()
                    : null;

                BeginInvoke(() =>
                {
                    using var dialog = new FolderBrowserDialog
                    {
                        Description = "Choose MovieBox Downloads Folder",
                        UseDescriptionForTitle = true,
                    };
                    if (!string.IsNullOrWhiteSpace(initial) && Directory.Exists(initial))
                    {
                        dialog.InitialDirectory = initial;
                    }
                    if (dialog.ShowDialog(this) == DialogResult.OK && !string.IsNullOrWhiteSpace(dialog.SelectedPath))
                    {
                        var response = JsonSerializer.Serialize(new
                        {
                            type = "folder_selected",
                            path = dialog.SelectedPath,
                        });
                        _webView.CoreWebView2.PostWebMessageAsJson(response);
                    }
                });
            }
        }
        catch
        {
        }
    }

    private async Task<string> StartBackendAsync()
    {
        var baseDir = AppContext.BaseDirectory;
        var backendExe = ResolveBackendExe(baseDir);
        if (backendExe is null)
        {
            throw new FileNotFoundException("Could not locate moviebox-desktop-server.exe.");
        }

        var uiDir = ResolveUiDir(baseDir);
        var psi = new ProcessStartInfo
        {
            FileName = backendExe,
            Arguments = uiDir is not null ? $"--ui-dir \"{uiDir}\"" : string.Empty,
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            WorkingDirectory = Path.GetDirectoryName(backendExe) ?? baseDir,
        };

        _backendProcess = Process.Start(psi) ?? throw new InvalidOperationException("Failed to launch backend server.");

        var tcs = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
        _ = Task.Run(async () =>
        {
            try
            {
                while (!_backendProcess.StandardOutput.EndOfStream)
                {
                    var line = await _backendProcess.StandardOutput.ReadLineAsync();
                    if (line is null) break;
                    if (line.StartsWith("READY ", StringComparison.Ordinal))
                    {
                        tcs.TrySetResult(line["READY ".Length..].Trim());
                        break;
                    }
                }
                if (!tcs.Task.IsCompleted)
                {
                    var err = await _backendProcess.StandardError.ReadToEndAsync();
                    tcs.TrySetException(new InvalidOperationException(
                        string.IsNullOrWhiteSpace(err) ? "Backend exited before ready." : err));
                }
            }
            catch (Exception ex)
            {
                tcs.TrySetException(ex);
            }
        });

        var completed = await Task.WhenAny(tcs.Task, Task.Delay(TimeSpan.FromSeconds(15)));
        if (completed != tcs.Task)
        {
            throw new TimeoutException("Backend server startup timed out.");
        }
        return await tcs.Task;
    }

    private static string? ResolveBackendExe(string baseDir)
    {
        var candidates = new[]
        {
            Path.Combine(baseDir, "moviebox-desktop-server.exe"),
            Path.GetFullPath(Path.Combine(baseDir, "..", "..", "..", "..", "target", "release", "moviebox-desktop-server.exe")),
            Path.GetFullPath(Path.Combine(baseDir, "..", "..", "..", "..", "target", "debug", "moviebox-desktop-server.exe")),
        };
        foreach (var path in candidates)
        {
            if (File.Exists(path)) return path;
        }
        return null;
    }

    private static string? ResolveUiDir(string baseDir)
    {
        var candidates = new[]
        {
            Path.Combine(baseDir, "ui"),
            Path.GetFullPath(Path.Combine(baseDir, "..", "..", "..", "ui")),
        };
        foreach (var path in candidates)
        {
            if (Directory.Exists(path) && File.Exists(Path.Combine(path, "index.html")))
                return path;
        }
        return null;
    }

    private void StopBackend()
    {
        try
        {
            if (_backendProcess is { HasExited: false })
            {
                _backendProcess.Kill(entireProcessTree: true);
                _backendProcess.WaitForExit(1500);
            }
        }
        catch
        {
        }
        finally
        {
            _backendProcess?.Dispose();
            _backendProcess = null;
        }
    }
}
