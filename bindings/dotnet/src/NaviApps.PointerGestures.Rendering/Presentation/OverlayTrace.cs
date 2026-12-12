using System.Collections.ObjectModel;
using NaviApps.PointerGestures.Recognition;

namespace NaviApps.PointerGestures.Rendering;

/// <summary>Immutable Rust-validated trace compared by its ordered directions, points and optional tail.</summary>
public sealed class OverlayTrace : IEquatable<OverlayTrace>
{
    private readonly SnapshotValues<Direction> directions;
    private readonly SnapshotValues<GesturePoint> points;

    internal TraceHandle Handle { get; }
    /// <summary>Captured cardinal directions copied from caller or native storage.</summary>
    public ReadOnlyCollection<Direction> Directions => directions;
    /// <summary>Origin and one endpoint per direction, in the same display space as the tail and viewport.</summary>
    public ReadOnlyCollection<GesturePoint> Points => points;
    /// <summary>Newest finite pointer position when supplied.</summary>
    public GesturePoint? Tail { get; }

    /// <summary>Copy and validate a nonempty direction sequence with matching finite coordinates.</summary>
    /// <exception cref="ArgumentException">Directions, counts or coordinates are invalid.</exception>
    public OverlayTrace(ReadOnlySpan<Direction> directions, ReadOnlySpan<GesturePoint> points, GesturePoint? tail = null)
    {
        var ownedDirections = directions.ToArray();
        var ownedPoints = points.ToArray();
        Handle = CreateHandle(ownedDirections, ownedPoints, tail)
            ?? throw new ArgumentException("Empty, invalid, mismatched or non-finite trace.");
        this.directions = SnapshotValues<Direction>.TakeOwned(ownedDirections);
        this.points = SnapshotValues<GesturePoint>.TakeOwned(ownedPoints);
        Tail = tail;
    }

    internal static unsafe OverlayTrace? FromSnapshot(GestureTrace snapshot, OverlayTrace? previous)
    {
        Native.EnsureAbi();
        var directions = snapshot.DirectionStorage;
        var points = snapshot.EndpointStorage;
        var tail = snapshot.Tail;
        fixed (Direction* directionData = directions.Span)
        fixed (GesturePoint* pointData = points.Span)
        {
            var converted = Native.TraceFromSnapshot(
                previous?.Handle.DangerousGetHandle() ?? 0, snapshot.Visible ? 1u : 0u, directionData,
                (nuint)directions.Count, pointData, (nuint)points.Count, tail ?? default, tail.HasValue ? 1u : 0u);
            GC.KeepAlive(previous);
            if (converted.Trace == 0) return null;
            var handle = new TraceHandle(converted.Trace);
            return converted.ReusedGeometry != 0 && previous is not null
                ? new OverlayTrace(handle, previous.directions, previous.points, tail)
                : new OverlayTrace(handle, directions.ShareStorage(), points.ShareStorage(), tail);
        }
    }

    private static unsafe TraceHandle? CreateHandle(ReadOnlySpan<Direction> directions, ReadOnlySpan<GesturePoint> points, GesturePoint? tail)
    {
        Native.EnsureAbi();
        fixed (Direction* data = directions)
        fixed (GesturePoint* pointData = points)
        {
            var pointer = Native.CreateTrace(data, (nuint)directions.Length, pointData, (nuint)points.Length, tail ?? default, tail.HasValue ? 1u : 0u);
            return pointer == 0 ? null : new TraceHandle(pointer);
        }
    }
    internal static OverlayTrace CopyBorrowed(nint borrowed, OverlayTrace? previous)
        => new(new TraceHandle(Native.CloneTrace(borrowed)), previous);

    private unsafe OverlayTrace(TraceHandle owned, OverlayTrace? previous = null)
    {
        Handle = owned;
        if (Handle.IsInvalid) throw new InvalidDataException("Invalid native trace.");
        var view = Native.TraceView(Handle);
        // Both handles keep their immutable Rust buffers alive during the comparison.
        var prior = previous is null ? default : Native.TraceView(previous.Handle);
        directions = previous is not null && view.Directions == prior.Directions && view.Count == prior.Count
            ? previous.directions
            : SnapshotValues<Direction>.TakeOwned(new ReadOnlySpan<Direction>(view.Directions, checked((int)view.Count)).ToArray());
        points = previous is not null && view.Points == prior.Points && view.PointCount == prior.PointCount
            ? previous.points
            : SnapshotValues<GesturePoint>.TakeOwned(new ReadOnlySpan<GesturePoint>(view.Points, checked((int)view.PointCount)).ToArray());
        Tail = view.TailPresent == 0 ? null : view.Tail;
        GC.KeepAlive(previous);
        GC.KeepAlive(owned);
    }
    /// <summary>Create an immutable tail replacement sharing native geometry and managed coordinates.</summary>
    public OverlayTrace WithTail(GesturePoint? tail)
    {
        var pointer = Native.TraceWithTail(Handle, tail ?? default, tail.HasValue ? 1u : 0u);
        if (pointer == 0) throw new ArgumentException("Tail must be finite.", nameof(tail));
        return new OverlayTrace(new TraceHandle(pointer), directions, points, tail);
    }
    private OverlayTrace(TraceHandle handle, SnapshotValues<Direction> directions, SnapshotValues<GesturePoint> points, GesturePoint? tail)
    { Handle = handle; this.directions = directions; this.points = points; Tail = tail; }
    /// <summary>Test conservative stroke/tail visibility using immutable Rust-owned cached bounds.</summary>
    public bool Intersects(Bounds viewport, double lineWidth = 0) => Native.TraceIntersects(Handle, viewport, lineWidth) != 0;

    /// <inheritdoc/>
    public bool Equals(OverlayTrace? other)
        => ReferenceEquals(this, other)
        || (other is not null && Tail == other.Tail && directions.Equals(other.directions) && points.Equals(other.points));

    /// <inheritdoc/>
    public override bool Equals(object? obj) => obj is OverlayTrace trace && Equals(trace);

    /// <inheritdoc/>
    public override int GetHashCode() => HashCode.Combine(Tail, directions, points);

    /// <summary>Compare immutable trace values, including null.</summary>
    public static bool operator ==(OverlayTrace? left, OverlayTrace? right)
        => left is null ? right is null : left.Equals(right);

    /// <summary>Check whether two trace values differ.</summary>
    public static bool operator !=(OverlayTrace? left, OverlayTrace? right) => !(left == right);
}

