using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using SXNG.Launcher.Models;
using SXNG.Launcher.Services;

namespace SXNG.Launcher.Pages;

public sealed partial class SettingsPage : Page
{
    private bool _canSave;

    public SettingsPage()
    {
        InitializeComponent();
        LoadPreferences();
        SizeChanged += LayoutChanged;
        Loaded += (_, _) => App.Shell.FocusInitial(LanguagePicker);
    }

    private void LoadPreferences()
    {
        _canSave = false;
        var preferences = App.Preferences;
        LanguagePicker.SelectedIndex = preferences.Language == "en" ? 1 : 0;
        MaterialPicker.SelectedIndex = preferences.UseGlass ? 0 : 1;
        AnimationsSwitch.IsOn = preferences.Animations;
        StartupPicker.SelectedIndex = preferences.StartupPage == Section.Library ? 1 : 0;
        MaximizedSwitch.IsOn = preferences.StartMaximized;
        _canSave = true;
    }

    private void Preferences_Changed(object sender, RoutedEventArgs e)
    {
        if (!_canSave) return;

        var updated = new LauncherPreferences
        {
            Language = LanguagePicker.SelectedIndex == 1 ? "en" : "es",
            UseGlass = MaterialPicker.SelectedIndex == 0,
            Animations = AnimationsSwitch.IsOn,
            StartupPage = StartupPicker.SelectedIndex == 1 ? Section.Library : Section.Home,
            StartMaximized = MaximizedSwitch.IsOn,
        };
        bool saved = App.UpdatePreferences(updated);
        SaveError.IsOpen = !saved;
        if (!saved) LoadPreferences();
    }

    private void LayoutChanged(object sender, SizeChangedEventArgs e)
    {
        bool wide = e.NewSize.Width >= 1450;
        SettingsLayout.Padding = wide ? new Thickness(40, 28, 40, 28) : new Thickness(28, 22, 28, 28);
        SettingsLayout.ColumnSpacing = wide ? 20 : 0;
        SettingsColumn.Width = new GridLength(wide ? Math.Min(e.NewSize.Width * 0.47, 840) : Math.Clamp(e.NewSize.Width - 56, 0, 840));
        SettingsAside.Width = new GridLength(wide ? Math.Min(e.NewSize.Width * 0.33, 600) : 0);
        Grid.SetRow(ApplicationGroup, wide ? 2 : 4);
        Grid.SetRowSpan(ApplicationGroup, wide ? 2 : 1);
        Grid.SetColumn(ApplicationGroup, wide ? 1 : 0);
    }
}
