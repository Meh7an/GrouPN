using GrouPN.ViewModels.Status;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

/// <summary>The route figure: one pattern per <see cref="RouteLine"/>.</summary>
public sealed partial class RouteFigure : UserControl
{
    public static readonly DependencyProperty LinesProperty = DependencyProperty.Register(
        nameof(Lines),
        typeof(IReadOnlyList<RouteLine>),
        typeof(RouteFigure),
        new PropertyMetadata(null));

    public static readonly DependencyProperty AccessibleNameProperty =
        DependencyProperty.Register(
            nameof(AccessibleName),
            typeof(string),
            typeof(RouteFigure),
            new PropertyMetadata(""));

    public RouteFigure()
    {
        InitializeComponent();
    }

    public IReadOnlyList<RouteLine>? Lines
    {
        get => (IReadOnlyList<RouteLine>?)GetValue(LinesProperty);
        set => SetValue(LinesProperty, value);
    }

    /// <summary>"Routes now: …", listing every line.</summary>
    public string AccessibleName
    {
        get => (string)GetValue(AccessibleNameProperty);
        set => SetValue(AccessibleNameProperty, value);
    }

    protected override AutomationPeer OnCreateAutomationPeer() => new FigurePeer(this);

    /// <summary>
    /// Presents the figure as one image with a name, so the lines are read as one sentence and
    /// not item by item.
    /// </summary>
    private sealed partial class FigurePeer(RouteFigure owner)
        : FrameworkElementAutomationPeer(owner)
    {
        protected override AutomationControlType GetAutomationControlTypeCore() =>
            AutomationControlType.Image;

        protected override string GetNameCore() => owner.AccessibleName;

        protected override IList<AutomationPeer> GetChildrenCore() => [];
    }
}

/// <summary>Picks a route line's template by its pattern.</summary>
public sealed partial class RouteTemplateSelector : DataTemplateSelector
{
    public DataTemplate? Through { get; set; }

    public DataTemplate? Direct { get; set; }

    public DataTemplate? Waiting { get; set; }

    public DataTemplate? Unreachable { get; set; }

    public DataTemplate? Bypassed { get; set; }

    protected override DataTemplate? SelectTemplateCore(object item) =>
        item is RouteLine line
            ? line.Pattern switch
            {
                RoutePattern.Through => Through,
                RoutePattern.Waiting => Waiting,
                RoutePattern.Unreachable => Unreachable,
                RoutePattern.Bypassed => Bypassed,
                _ => Direct,
            }
            : Direct;

    protected override DataTemplate? SelectTemplateCore(object item, DependencyObject container) =>
        SelectTemplateCore(item);
}
