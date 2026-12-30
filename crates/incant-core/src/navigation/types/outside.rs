//! What is known of a few types of the libraries that nearly every project uses. A class may inherit from one of them, or
//! a function without a name be given to one of their functions, and names in it mean what is around it all the same.

#[rustfmt::skip]
const OBJECT: &[&str] =
    &["clone", "equals", "finalize", "getClass", "hashCode", "notify", "notifyAll", "toString", "wait"];

/// The members of types by their last names, besides those that every type has.
#[rustfmt::skip]
const TYPES: &[(&str, &[&str])] = &[
    ("AbstractAction", &[
        "addPropertyChangeListener", "changeSupport", "enabled", "firePropertyChange", "getKeys",
        "getPropertyChangeListeners", "getValue", "isEnabled", "putValue", "removePropertyChangeListener", "setEnabled",
    ]),
    ("Any", &[]),
    ("AutoCloseable", &["close"]),
    ("BiConsumer", &["accept", "andThen"]),
    ("BiFunction", &["andThen", "apply"]),
    ("Callable", &["call"]),
    ("Cloneable", &[]),
    ("Closeable", &["close"]),
    ("Comparable", &["compareTo"]),
    ("Comparator", &[
        "compare", "reversed", "thenComparing", "thenComparingDouble", "thenComparingInt", "thenComparingLong",
    ]),
    ("Consumer", &["accept", "andThen"]),
    ("ComponentAdapter", &[]),
    ("ContainerAdapter", &[]),
    ("Exception", THROWABLE),
    ("FocusAdapter", &[]),
    ("Function", &["andThen", "apply", "compose"]),
    ("IllegalArgumentException", THROWABLE),
    ("IllegalStateException", THROWABLE),
    ("InternalFrameAdapter", &[]),
    ("KeyAdapter", &[]),
    ("MouseAdapter", &[]),
    ("MouseInputAdapter", &[]),
    ("MouseMotionAdapter", &[]),
    ("Object", &[]),
    ("Predicate", &["and", "negate", "or", "test"]),
    ("Runnable", &["run"]),
    ("RuntimeException", THROWABLE),
    ("Serializable", &[]),
    ("Supplier", &["get"]),
    ("SwingWorker", &[
        "addPropertyChangeListener", "cancel", "doInBackground", "done", "execute", "firePropertyChange", "get",
        "getProgress", "getPropertyChangeSupport", "getState", "isCancelled", "isDone", "process", "publish",
        "removePropertyChangeListener", "run", "setProgress",
    ]),
    ("Throwable", THROWABLE),
    ("TimerTask", &["cancel", "run", "scheduledExecutionTime"]),
    ("TypeReference", &["compareTo", "getType"]),
    ("TypeToken", &["getRawType", "getType"]),
    ("WindowAdapter", &[]),
];

#[rustfmt::skip]
const THROWABLE: &[&str] = &[
    "addSuppressed", "fillInStackTrace", "getCause", "getLocalizedMessage", "getMessage", "getStackTrace",
    "getSuppressed", "initCause", "printStackTrace", "setStackTrace",
];

/// Functions of Kotlin and Groovy, and types that are made of one, whose lambda knows no members of something else
/// without a dot.
#[rustfmt::skip]
const PLAIN: &[&str] = &[
    "ActionListener", "BiFunction", "Callable", "Comparator", "Consumer", "Function", "Predicate", "Runnable", "Supplier",
    "Thread", "all", "also", "any", "associate", "associateBy", "associateWith", "collectEntries", "collectMany",
    "computeIfAbsent", "count", "distinctBy", "dropWhile", "each", "eachWithIndex", "every", "filter", "filterIndexed",
    "filterIsInstance", "filterKeys", "filterNot", "filterValues", "find", "findAll", "findLast", "first",
    "firstNotNullOf", "firstNotNullOfOrNull", "firstOrNull", "flatMap", "fold", "forEach", "forEachIndexed", "getOrElse",
    "getOrPut", "groupBy", "groupingBy", "ifBlank", "ifEmpty", "ifPresent", "indexOfFirst", "indexOfLast", "inject",
    "invokeAndWait", "invokeLater", "joinToString", "last", "lastOrNull", "lazy", "let", "map", "mapIndexed", "mapKeys",
    "mapNotNull", "mapNotNullTo", "mapTo", "mapValues", "maxBy", "maxByOrNull", "maxOf", "maxOfOrNull", "minBy",
    "minByOrNull", "minOf", "minOfOrNull", "none", "onEach", "onFailure", "onSuccess", "orElseGet", "partition",
    "recover", "reduce", "removeAll", "removeIf", "repeat", "replace", "require", "requireNotNull", "runCatching",
    "single", "singleOrNull", "sort", "sortBy", "sortByDescending", "sortWith", "sortedBy", "sortedByDescending",
    "sortedWith", "sumBy", "sumOf", "synchronized", "takeIf", "takeUnless", "takeWhile", "thread", "times", "use",
    "useLines", "withLock",
];

/// Those that Kotlin has for a value of any type.
const FOR_ALL: &[&str] =
    &["also", "apply", "equals", "hashCode", "javaClass", "let", "run", "takeIf", "takeUnless", "to", "toString"];

/// Whether every object has a member of this name.
pub(super) fn has_every_object(name: &str) -> bool {
    OBJECT.contains(&name)
}

pub(super) fn has_every_value(name: &str) -> bool {
    FOR_ALL.contains(&name)
}

/// Whether a type may have a member of this name.
pub(super) fn may_have(path: &str, name: &str) -> bool {
    let last = path.rsplit('.').next().unwrap_or(path);
    let Some((_, members)) = TYPES.iter().find(|t| t.0 == last) else {
        // One of those has only functions that are called when something happens.
        return !last.ends_with("Listener");
    };
    let is_accessor = |member: &str| {
        let rest = member.strip_prefix("get").or_else(|| member.strip_prefix("set"));
        rest.is_some_and(|rest| rest.eq_ignore_ascii_case(name))
    };
    members.iter().any(|&member| member == name || is_accessor(member))
}

pub(super) fn is_plain(function: &str) -> bool {
    PLAIN.contains(&function) || function.ends_with("Listener")
}
