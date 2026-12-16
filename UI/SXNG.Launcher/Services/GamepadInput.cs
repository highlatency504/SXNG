using Microsoft.UI.Dispatching;
using Windows.Gaming.Input;

namespace SXNG.Launcher.Services;

public enum PadAction
{
    Up, Down, Left, Right,
    Accept,       // A
    Back,         // B
    Settings,     // Y
    PrevSection,  // LB
    NextSection,  // RB
    View,         // Vista
    Menu,         // Menú
}

/// <summary>
/// Lee el primer mando con Windows.Gaming.Input (XInput/GIP) a ~60 Hz y emite acciones con
/// repetición automática en las direcciones. Todo ocurre en el hilo de la interfaz.
/// </summary>
public sealed class GamepadInput : IDisposable
{
    private const double StickThreshold = 0.55;
    private const long FirstRepeatMs = 420;
    private const long RepeatMs = 130;

    private readonly DispatcherQueue _dispatcher;
    private readonly DispatcherQueueTimer _timer;
    private Gamepad? _pad;
    private GamepadButtons _previous;
    private PadAction? _heldDirection;
    private long _nextRepeatAt;

    public event EventHandler<PadAction>? ActionInvoked;
    public event EventHandler? ConnectionChanged;

    public bool IsConnected => _pad is not null;

    public GamepadInput(DispatcherQueue dispatcher)
    {
        _dispatcher = dispatcher;
        Gamepad.GamepadAdded += OnGamepadsChanged;
        Gamepad.GamepadRemoved += OnGamepadsChanged;

        _timer = dispatcher.CreateTimer();
        _timer.Interval = TimeSpan.FromMilliseconds(16);
        _timer.Tick += (_, _) => Poll();
        Refresh();
        _timer.Start();
    }

    /// <summary>Batería en %, o null si el mando no la informa (cable, o mando sin batería).</summary>
    public int? BatteryPercent()
    {
        var report = _pad?.TryGetBatteryReport();
        if (report?.FullChargeCapacityInMilliwattHours is int full && full > 0 &&
            report.RemainingCapacityInMilliwattHours is int remaining)
            return Math.Clamp(remaining * 100 / full, 0, 100);
        return null;
    }

    private void OnGamepadsChanged(object? sender, Gamepad e) => _dispatcher.TryEnqueue(Refresh);

    private void Refresh()
    {
        var pad = Gamepad.Gamepads.FirstOrDefault();
        if (ReferenceEquals(pad, _pad)) return;
        _pad = pad;
        _previous = GamepadButtons.None;
        _heldDirection = null;
        ConnectionChanged?.Invoke(this, EventArgs.Empty);
    }

    private void Poll()
    {
        if (_pad is null) return;

        GamepadReading r;
        try { r = _pad.GetCurrentReading(); }
        catch { return; }

        var pressed = r.Buttons & ~_previous;
        _previous = r.Buttons;

        if (pressed.HasFlag(GamepadButtons.A)) Raise(PadAction.Accept);
        if (pressed.HasFlag(GamepadButtons.B)) Raise(PadAction.Back);
        if (pressed.HasFlag(GamepadButtons.Y)) Raise(PadAction.Settings);
        if (pressed.HasFlag(GamepadButtons.LeftShoulder)) Raise(PadAction.PrevSection);
        if (pressed.HasFlag(GamepadButtons.RightShoulder)) Raise(PadAction.NextSection);
        if (pressed.HasFlag(GamepadButtons.View)) Raise(PadAction.View);
        if (pressed.HasFlag(GamepadButtons.Menu)) Raise(PadAction.Menu);

        PadAction? direction =
            r.Buttons.HasFlag(GamepadButtons.DPadLeft) || r.LeftThumbstickX < -StickThreshold ? PadAction.Left :
            r.Buttons.HasFlag(GamepadButtons.DPadRight) || r.LeftThumbstickX > StickThreshold ? PadAction.Right :
            r.Buttons.HasFlag(GamepadButtons.DPadUp) || r.LeftThumbstickY > StickThreshold ? PadAction.Up :
            r.Buttons.HasFlag(GamepadButtons.DPadDown) || r.LeftThumbstickY < -StickThreshold ? PadAction.Down :
            null;

        long now = Environment.TickCount64;
        if (direction is null)
        {
            _heldDirection = null;
        }
        else if (direction != _heldDirection)
        {
            _heldDirection = direction;
            _nextRepeatAt = now + FirstRepeatMs;
            Raise(direction.Value);
        }
        else if (now >= _nextRepeatAt)
        {
            _nextRepeatAt = now + RepeatMs;
            Raise(direction.Value);
        }
    }

    private void Raise(PadAction action) => ActionInvoked?.Invoke(this, action);

    public void Dispose()
    {
        _timer.Stop();
        Gamepad.GamepadAdded -= OnGamepadsChanged;
        Gamepad.GamepadRemoved -= OnGamepadsChanged;
    }
}

/// <summary>Una página que quiere tratar el mando antes que la navegación por foco por defecto.</summary>
public interface IPadTarget
{
    bool HandlePad(PadAction action);
}
