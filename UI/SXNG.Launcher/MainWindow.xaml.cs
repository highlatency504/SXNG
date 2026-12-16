using System.Runtime.InteropServices;
using Microsoft.UI;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Animation;
using SXNG.Launcher.Models;
using SXNG.Launcher.Pages;
using SXNG.Launcher.Services;
using Windows.Graphics;
using VirtualKey = Windows.System.VirtualKey;

namespace SXNG.Launcher;

public sealed partial class MainWindow : Window
{
    private static readonly Section[] NavOrder = [Section.Home, Section.Library, Section.Compatibility, Section.Sessions, Section.Settings];
    private const double BackdropOpacity = 0.78;
    private const double SidebarWidth = 188;

    private readonly DispatcherQueueTimer _noticeTimer;
    private readonly ProjectLinks _projectLinks = ProjectLinks.Load();
    private Section? _current;
    private Section _lastNormalSection = Section.Home;
    private bool _windowActive = true;
    private ImageSource? _backdropSource;

    public GameLibrary Library { get; } = GameLibrary.CreateSample();
    public GamepadInput Pad { get; }
    public Game SelectedGame { get; set; }

    /// <summary>Se dispara cuando se conecta o desconecta un mando.</summary>
    public event EventHandler? PadStatusChanged;

    public MainWindow()
    {
        InitializeComponent();
        App.Shell = this;
        SelectedGame = Library.LastPlayed!;

        ConfigureWindow();
        DonateLinkButton.IsEnabled = _projectLinks.Donate is not null;
        ProjectLinkButton.IsEnabled = _projectLinks.Project is not null;
        ProjectLinkLabel.Text = _projectLinks.ProjectLabel;
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(ProjectLinkButton, _projectLinks.ProjectLabel);

        Pad = new GamepadInput(DispatcherQueue);
        Pad.ActionInvoked += OnPadAction;
        Pad.ConnectionChanged += (_, _) => PadStatusChanged?.Invoke(this, EventArgs.Empty);

        _noticeTimer = DispatcherQueue.CreateTimer();
        _noticeTimer.Interval = TimeSpan.FromSeconds(3.2);
        _noticeTimer.IsRepeating = false;
        _noticeTimer.Tick += (_, _) => Motion.Fade(NoticeHost, 0, 300);

        Activated += (_, e) => _windowActive = e.WindowActivationState != WindowActivationState.Deactivated;
        Closed += (_, _) => Pad.Dispose();

        ApplyAppearance();
        Navigate(App.Preferences.StartupPage);
    }

    // ---------- Ventana ----------

    private void ConfigureWindow()
    {
        Title = "S·X | Next Generation Emulation";
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);

        string iconPath = Path.Combine(AppContext.BaseDirectory, "Assets", "Brand", "SXNG.ico");
        if (File.Exists(iconPath))
            AppWindow.SetIcon(iconPath);

        var bar = AppWindow.TitleBar;
        bar.PreferredHeightOption = TitleBarHeightOption.Tall;
        bar.ButtonBackgroundColor = Colors.Transparent;
        bar.ButtonInactiveBackgroundColor = Colors.Transparent;
        bar.ButtonForegroundColor = Colors.White;
        bar.ButtonInactiveForegroundColor = ColorHelper.FromArgb(0x88, 0xFF, 0xFF, 0xFF);
        bar.ButtonHoverBackgroundColor = ColorHelper.FromArgb(0x22, 0xFF, 0xFF, 0xFF);
        bar.ButtonHoverForegroundColor = Colors.White;
        bar.ButtonPressedBackgroundColor = ColorHelper.FromArgb(0x33, 0xFF, 0xFF, 0xFF);
        bar.ButtonPressedForegroundColor = Colors.White;

        double scale = GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this)) / 96.0;
        var area = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Nearest).WorkArea;
        if (AppWindow.Presenter is OverlappedPresenter presenter)
        {
            presenter.PreferredMinimumWidth = Math.Min((int)(1040 * scale), area.Width);
            presenter.PreferredMinimumHeight = Math.Min((int)(580 * scale), area.Height);
        }

        // Tamaño inicial en píxeles lógicos, convertido a físicos según el DPI del monitor.
        int width = Math.Min((int)(1344 * scale), (int)(area.Width * 0.94));
        int height = Math.Min((int)(760 * scale), (int)(area.Height * 0.94));
        AppWindow.MoveAndResize(new RectInt32(
            area.X + (area.Width - width) / 2, area.Y + (area.Height - height) / 2, width, height));
        if (App.Preferences.StartMaximized && AppWindow.Presenter is OverlappedPresenter startupPresenter)
            startupPresenter.Maximize();
    }

    [DllImport("user32.dll")]
    private static extern uint GetDpiForWindow(IntPtr hwnd);

    private void ToggleFullScreen()
    {
        bool full = AppWindow.Presenter.Kind == AppWindowPresenterKind.FullScreen;
        AppWindow.SetPresenter(full ? AppWindowPresenterKind.Overlapped : AppWindowPresenterKind.FullScreen);
    }

    // ---------- Navegación ----------

    public void Navigate(Section section)
    {
        if (section == _current) return;
        _current = section;

        bool controller = section == Section.ControllerMode;
        Sidebar.Visibility = controller ? Visibility.Collapsed : Visibility.Visible;
        SidebarColumn.Width = new GridLength(controller ? 0 : SidebarWidth);

        if (!controller)
        {
            _lastNormalSection = section;
            var nav = NavButton(section);
            if (nav.IsChecked != true) nav.IsChecked = true;
        }

        Type page = section switch
        {
            Section.Library => typeof(LibraryPage),
            Section.Compatibility => typeof(CompatibilityPage),
            Section.Sessions => typeof(SessionsPage),
            Section.ControllerMode => typeof(ControllerModePage),
            Section.Settings => typeof(SettingsPage),
            _ => typeof(HomePage),
        };
        NavigationTransitionInfo transition = Motion.IsEnabled
            ? new EntranceNavigationTransitionInfo()
            : new SuppressNavigationTransitionInfo();
        ContentFrame.Navigate(page, null, transition);
    }

    public void EnterControllerMode() => Navigate(Section.ControllerMode);
    public void ExitControllerMode() => Navigate(_lastNormalSection);

    private RadioButton NavButton(Section s) => s switch
    {
        Section.Library => NavLibrary,
        Section.Compatibility => NavCompatibility,
        Section.Sessions => NavSessions,
        Section.Settings => NavSettings,
        _ => NavHome,
    };

    private void Nav_Checked(object sender, RoutedEventArgs e)
    {
        if (sender is RadioButton { Tag: string tag } && Enum.TryParse<Section>(tag, out var section))
            Navigate(section);
    }

    private void ControllerMode_Click(object sender, RoutedEventArgs e) => EnterControllerMode();

    private async void Donate_Click(object sender, RoutedEventArgs e) =>
        await OpenProjectLink(_projectLinks.Donate, UiStrings.Text("El enlace para apoyar el proyecto está pendiente de configurar.", "The support link is not configured."));

    private async void Project_Click(object sender, RoutedEventArgs e) =>
        await OpenProjectLink(_projectLinks.Project, UiStrings.Text("El enlace del proyecto está pendiente de configurar.", "The project link is not configured."));

    private async Task OpenProjectLink(Uri? url, string unavailable)
    {
        if (url is null)
        {
            ShowNotice(unavailable);
            return;
        }

        if (!await Windows.System.Launcher.LaunchUriAsync(url))
            ShowNotice(UiStrings.Text("Windows no pudo abrir el enlace en el navegador.", "Windows could not open the link in your browser."));
    }

    // ---------- Acciones compartidas ----------

    public void Launch(Game game)
    {
        SelectedGame = game;
        ShowNotice(UiStrings.Text($"Iniciando «{game.Title}»… El núcleo de emulación todavía no está conectado.",
            $"Launching {game.Title}… The emulation core is not connected yet."));
    }

    /// <summary>
    /// Foco inicial de una página. Con mando se marca con el anillo (se navega con él); con ratón se
    /// enfoca sin anillo, para no dejar un recuadro blanco sobre un botón que nadie ha tocado.
    /// </summary>
    public void FocusInitial(Control control) =>
        control.Focus(Pad.IsConnected ? FocusState.Keyboard : FocusState.Pointer);

    public void ShowNotice(string message)
    {
        NoticeText.Text = message;
        Motion.Fade(NoticeHost, 1, 180);
        _noticeTimer.Stop();
        _noticeTimer.Start();
    }

    /// <summary>
    /// Funde el fondo hacia la carátula del juego. Cada cambio apila una capa nueva que aparece encima
    /// de la actual; al terminar el fundido se retiran las de debajo. Así no hay saltos aunque se
    /// cambie de juego varias veces seguidas (con dos capas fijas, la que se reutiliza "salta").
    /// </summary>
    internal void ApplyAppearance()
    {
        bool glass = App.Preferences.UseGlass;
        SystemBackdrop = glass ? new DesktopAcrylicBackdrop() : null;
        BackdropHost.Visibility = BackdropVeil.Visibility = glass ? Visibility.Visible : Visibility.Collapsed;
        SolidBackdrop.Visibility = glass ? Visibility.Collapsed : Visibility.Visible;

        if (!glass)
        {
            BackdropHost.Children.Clear();
            _backdropSource = null;
        }
        else if (SelectedGame is { } game)
        {
            SetBackdrop(game);
        }
    }

    public void SetBackdrop(Game game)
    {
        if (!App.Preferences.UseGlass) return;
        var source = CoverArt.Backdrop(game);
        if (ReferenceEquals(source, _backdropSource)) return;
        _backdropSource = source;

        var layer = new Image
        {
            Source = source,
            Stretch = Stretch.UniformToFill,
            Opacity = 0,
            IsHitTestVisible = false,
            RenderTransformOrigin = new Windows.Foundation.Point(0.5, 0.5),
            RenderTransform = new ScaleTransform { ScaleX = 1.06, ScaleY = 1.06 },
        };
        BackdropHost.Children.Add(layer);

        if (!Motion.IsEnabled)
        {
            BackdropHost.Children.Clear();
            layer.Opacity = source is null ? 0 : BackdropOpacity;
            BackdropHost.Children.Add(layer);
            return;
        }

        var sb = new Storyboard();
        Motion.Add(sb, layer, "Opacity", source is null ? 0 : BackdropOpacity, 700);
        // Ligero "asentamiento" de la imagen al entrar, para que el cambio se sienta vivo.
        Motion.Add(sb, layer.RenderTransform, "ScaleX", 1.0, 1200);
        Motion.Add(sb, layer.RenderTransform, "ScaleY", 1.0, 1200);
        sb.Completed += (_, _) =>
        {
            int index = BackdropHost.Children.IndexOf(layer);
            for (int i = index - 1; i >= 0; i--) BackdropHost.Children.RemoveAt(i);
        };
        sb.Begin();
    }

    // ---------- Entrada ----------

    private void Root_PreviewKeyDown(object sender, KeyRoutedEventArgs e)
    {
        switch (e.Key)
        {
            case VirtualKey.F11:
                ToggleFullScreen();
                e.Handled = true;
                break;
            case VirtualKey.Escape when _current == Section.ControllerMode:
                ExitControllerMode();
                e.Handled = true;
                break;
            case >= VirtualKey.GamepadA and <= VirtualKey.GamepadRightThumbstickLeft:
                // El mando se lee con Windows.Gaming.Input; evitamos que XAML lo procese dos veces.
                e.Handled = true;
                break;
        }
    }

    private void OnPadAction(object? sender, PadAction action)
    {
        if (!_windowActive) return;
        if (ContentFrame.Content is IPadTarget target && target.HandlePad(action)) return;

        switch (action)
        {
            case PadAction.Up: MoveFocus(FocusNavigationDirection.Up); break;
            case PadAction.Down: MoveFocus(FocusNavigationDirection.Down); break;
            case PadAction.Left: MoveFocus(FocusNavigationDirection.Left); break;
            case PadAction.Right: MoveFocus(FocusNavigationDirection.Right); break;
            case PadAction.Accept: InvokeFocused(); break;
            case PadAction.Back:
                if (_current == Section.ControllerMode) ExitControllerMode();
                else if (_current != Section.Home) Navigate(Section.Home);
                break;
            case PadAction.PrevSection: CycleSection(-1); break;
            case PadAction.NextSection: CycleSection(+1); break;
            case PadAction.View:
                if (_current == Section.ControllerMode) ExitControllerMode();
                else EnterControllerMode();
                break;
            case PadAction.Menu: ToggleFullScreen(); break;
        }
    }

    private void CycleSection(int delta)
    {
        if (_current is not { } current || current == Section.ControllerMode) return;
        int i = Array.IndexOf(NavOrder, current);
        Navigate(NavOrder[(i + delta + NavOrder.Length) % NavOrder.Length]);
    }

    private void MoveFocus(FocusNavigationDirection direction)
    {
        var root = RootGrid.XamlRoot;
        if (FocusManager.GetFocusedElement(root) is null)
        {
            if (FocusManager.FindFirstFocusableElement(ContentFrame) is Control first)
                first.Focus(FocusState.Keyboard);
            return;
        }
        FocusManager.TryMoveFocus(direction, new FindNextElementOptions { SearchRoot = root.Content });
    }

    private void InvokeFocused()
    {
        switch (FocusManager.GetFocusedElement(RootGrid.XamlRoot))
        {
            case Button button:
                new ButtonAutomationPeer(button).Invoke();
                break;
            case RadioButton radio:
                radio.IsChecked = true;
                break;
            case ToggleButton toggle:
                toggle.IsChecked = toggle.IsChecked != true;
                break;
        }
    }
}
