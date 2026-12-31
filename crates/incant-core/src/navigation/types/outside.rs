//! What is known of a few types of the libraries that nearly every project uses. A class may inherit from one of them, or
//! a function without a name be given to one of their functions, and names in it mean what is around it all the same.

use super::record::Tongue;
use std::cmp::Ordering;

const OBJECT: &str = "clone equals finalize getClass hashCode notify notifyAll toString wait";

/// The members of types by their last names, besides those that every type has.
const TYPES: &[(&str, &str)] = &[
    (
        "AbstractAction",
        "addPropertyChangeListener changeSupport enabled firePropertyChange getKeys getPropertyChangeListeners \
         getValue isEnabled putValue removePropertyChangeListener setEnabled",
    ),
    ("Any", ""),
    ("AutoCloseable", "close"),
    ("BiConsumer", "accept andThen"),
    ("BiFunction", "andThen apply"),
    ("BiPredicate", "and negate or test"),
    ("BinaryOperator", "andThen apply"),
    ("Callable", "call"),
    ("Cloneable", ""),
    ("Closeable", "close"),
    ("Comparable", "compareTo"),
    ("Comparator", "compare reversed thenComparing thenComparingDouble thenComparingInt thenComparingLong"),
    ("ComponentAdapter", ""),
    ("Consumer", "accept andThen"),
    ("ContainerAdapter", ""),
    ("Entry", "getKey getValue setValue"),
    ("Enum", "compareTo describeConstable getDeclaringClass name ordinal"),
    ("Enumeration", "asIterator hasMoreElements nextElement"),
    ("Error", THROWABLE),
    ("EventListener", ""),
    ("EventObject", "getSource source"),
    ("Exception", THROWABLE),
    ("FileFilter", "accept getDescription"),
    ("FilenameFilter", "accept"),
    ("FocusAdapter", ""),
    ("Function", "andThen apply compose"),
    ("Future", "cancel exceptionNow get isCancelled isDone resultNow state"),
    ("IOException", THROWABLE),
    ("IllegalArgumentException", THROWABLE),
    ("IllegalStateException", THROWABLE),
    ("IntFunction", "apply"),
    ("InternalFrameAdapter", ""),
    ("InvocationHandler", "invoke invokeDefault"),
    ("Iterable", "forEach iterator spliterator"),
    ("Iterator", "forEachRemaining hasNext next remove"),
    ("KeyAdapter", ""),
    ("MouseAdapter", ""),
    ("MouseInputAdapter", ""),
    ("MouseMotionAdapter", ""),
    ("Object", ""),
    ("Predicate", "and negate or test"),
    ("Record", ""),
    ("Runnable", "run"),
    ("RuntimeException", THROWABLE),
    ("Serializable", ""),
    ("Supplier", "get"),
    (
        "SwingWorker",
        "addPropertyChangeListener cancel doInBackground done execute firePropertyChange get getProgress \
         getPropertyChangeSupport getState isCancelled isDone process publish removePropertyChangeListener run \
         setProgress",
    ),
    ("ThreadFactory", "newThread"),
    ("Throwable", THROWABLE),
    ("TimerTask", "cancel run scheduledExecutionTime"),
    ("TypeReference", "compareTo getType"),
    ("TypeToken", "getRawType getType"),
    ("UnaryOperator", "andThen apply compose"),
    ("UnsupportedOperationException", THROWABLE),
    ("WindowAdapter", ""),
];

const THROWABLE: &str = "\
    addSuppressed fillInStackTrace getCause getLocalizedMessage getMessage getStackTrace getSuppressed initCause \
    printStackTrace setStackTrace";

/// Functions of Kotlin and Groovy, and types that are made of one, whose lambda knows no members of something else
/// without a dot.
const PLAIN: &str = "\
    ActionListener BiFunction Callable Comparator Consumer Function Predicate Runnable Supplier Thread all also any \
    associate associateBy associateWith collectEntries collectMany computeIfAbsent count distinctBy dropWhile each \
    eachWithIndex every filter filterIndexed filterIsInstance filterKeys filterNot filterValues find findAll findLast \
    first firstNotNullOf firstNotNullOfOrNull firstOrNull flatMap fold forEach forEachIndexed getOrElse getOrPut \
    groupBy groupingBy ifBlank ifEmpty ifPresent indexOfFirst indexOfLast inject invokeAndWait invokeLater \
    joinToString last lastOrNull lazy let map mapIndexed mapKeys mapNotNull mapNotNullTo mapTo mapValues maxBy \
    maxByOrNull maxOf maxOfOrNull minBy minByOrNull minOf minOfOrNull none onEach onFailure onSuccess orElseGet \
    partition recover reduce removeAll removeIf repeat replace require requireNotNull runCatching single singleOrNull \
    sort sortBy sortByDescending sortWith sortedBy sortedByDescending sortedWith sumBy sumOf synchronized takeIf \
    takeUnless takeWhile thread times use useLines withLock";

/// Those that Kotlin has for a value of any type.
const FOR_ALL: &str = "also apply equals hashCode javaClass let run takeIf takeUnless to toString";

/// What Kotlin and Groovy call by signs, in loops and for what gives a property its value.
const BY_KOTLIN: &str = "\
    compareTo contains dec div divAssign equals get getValue hasNext inc invoke iterator minus minusAssign mod next not \
    plus plusAssign provideDelegate rangeTo rangeUntil rem remAssign set setValue times timesAssign unaryMinus unaryPlus";
const BY_GROOVY: &str = "\
    and asBoolean asType bitwiseNegate call compareTo div equals getAt getProperty implies invokeMethod isCase iterator \
    leftShift methodMissing minus mod multiply negative next or plus positive power previous propertyMissing putAt \
    remainder rightShift rightShiftUnsigned setProperty xor";

/// The names of the types in classes and interfaces of Java, but for those that start with `Accessible`. What inherits
/// from one of these knows them by such a name.
const INNER: &str = "\
    AbortPolicy AbstractElement AbstractFormatter AbstractFormatterFactory AcceptAllFileFilter AccessMode Action \
    ActionScroller ActiveValue Alignment AlignmentAction ApproveSelectionAction ArbitrarilyJumpableGenerator \
    ArrowButtonListener AsynchronousCompletionTask Attribute AttributeContext AttributeUndoableEdit BCSChild \
    BCSIterator BCSSChild BCSSProxyServiceProvider BCSSServiceProvider BYTE_ARRAY BaselineResizeBehavior BasicCaret \
    BasicFileView BasicHighlighter BasicHorizontalLayoutManager BasicInternalFrameListener BasicReason \
    BasicVerticalLayoutManager BeepAction BevelBorderUIResource Bias BlockAction BlockElement BltBufferStrategy \
    BodyHandler BodyHandlers BodyPublisher BodyPublishers BodySubscriber BodySubscribers BoldAction BorderListener \
    BoxPainter BranchElement Builder ButtonActionListener ButtonAreaLayout ButtonBorder ButtonChangeListener \
    CHAR_ARRAY CallbackHandlerProtection CallerRunsPolicy CancelSelectionAction Capability Cause CellEditorHandler \
    CertPathRep CertificateRep ChangeHandler ChangeToParentDirectoryAction CharacterAction CharacterAttribute \
    CharacterConstants Characteristics ChildLocator ChildState CloseAction ColorAttribute ColorConstants \
    ColorSpaceType ComboBoxLayoutManager ComparisonType CompilationTask ComponentHandler ComponentPlacement \
    CompoundBorderUIResource ConditionObject Config Configuration Constraints Content Control CopyAction CutAction \
    CycleMethod DateEditor DecapsulatorSpi Decoder DefaultDocumentEvent DefaultEditor DefaultHighlightPainter \
    DefaultKeyTypedAction DefaultTextField Directive DirectiveKind DirectiveVisitor DirectoryComboBoxAction \
    DirectoryComboBoxModel DiscardOldestPolicy DiscardPolicy DividerLayout DockingListener DocumentationTask Double \
    DoubleClickListener DoubleMapMultiConsumer DragController DragWindow DropLocation DropTargetAutoScroller \
    DynamicUtilTreeNode EditorContainer EditorDelegate ElementBuffer ElementChange ElementEdit ElementSpec \
    EmptyBorderUIResource EmptySelectionModel EncapsulatorSpi Encoder Encoding Engineering Entry EnumDesc \
    EtchedBorderUIResource EventType Exports ExportsDirective Feature Field FieldBorder FileIcon16 FileRenderer \
    Filler Filter FilterBypass FilterComboBoxModel FilterComboBoxRenderer FilterInfo FlipBufferStrategy FlipContents \
    Float FlowStrategy Flush3DBorder FocusHandler FolderIcon16 FontAttribute FontConstants FontFamilyAction \
    FontSizeAction ForegroundAction ForkJoinWorkerThreadFactory FormAction FrameListener GetField GlassPaneDispatcher \
    GlyphPainter GoHomeAction Group HSBChangeListener HTMLFactory HTMLReader HTMLTextAction HandshakeStatus \
    HiddenAction Highlight HighlightPainter INPUT_STREAM ISO IconifyAction Info InsertBreakAction InsertContentAction \
    InsertHTMLTextAction InsertTabAction Instantiation IntMapMultiConsumer InternalFrameBorder InternalFrameLayout \
    InternalFramePropertyChangeListener InvocationKeyHandler InvocationMouseHandler InvocationMouseMotionHandler \
    IsindexAction ItalicAction ItemHandler Iterator JDesktopIcon JEditorPaneAccessibleHypertextSupport JIS \
    JumpableGenerator Key KeyBinding KeyHandler KeySelectionManager KeySetView KeyboardDownRightHandler \
    KeyboardEndHandler KeyboardHomeHandler KeyboardResizeToggleHandler KeyboardUpLeftHandler Kind LayerPainter \
    LazyInputMap LazyValue LeafElement LeapableGenerator Level LineBorderUIResource LinkController Linkage \
    ListDataHandler ListEditor ListMouseHandler ListMouseMotionHandler ListPainter ListSelectionHandler Listener \
    LoadStoreParameter Location LoginModuleControlFlag LongMapMultiConsumer LookAndFeelInfo Lookup LookupPolicy \
    ManagedBlocker MapMode MarginBorder MatteBorderUIResource MaximizeAction MenuBarBorder MenuItemBorder MessageType \
    MetalComboBoxLayoutManager MetalComboPopup MetalContainerListener MetalDockingListener \
    MetalPropertyChangeListener MetalPropertyListener MetalRolloverListener MinimizeAction ModalExclusionType \
    ModalityType ModelListener ModelWrapper Modifier MouseEventListener MouseHandler MouseInputHandler \
    MouseWheelHandler MoveAction NA Name NamedStyle NavigateAction NewFolderAction NextBytes NodeDimensions \
    NodeDimensionsHandler NumberEditor OfBoolean OfByte OfChar OfDouble OfField OfFloat OfInt OfLong OfMethod \
    OfPlatform OfPrimitive OfShort OfVirtual OpenAction Opens OpensDirective Option OptionDialogBorder Origin Other \
    PSpecified PaintContext PaletteBorder PaletteCloseIcon ParagraphAction ParagraphAttribute ParagraphConstants \
    ParallelGroup Parameters Parser ParserCallback PasswordProtection PasteAction PathElement PathFactory \
    PopupMenuBorder PreAction PrintMode PrivateKeyEntry Processor PropertyChangeHandler PropertyHandler \
    PropertyListener ProtectionParameter Provides ProvidesDirective ProxyLazyValue Purpose PushPromiseHandler \
    PutField READER RadioButtonBorder ReadLock Reason Redirect RequestorType Requires RequiresDirective Reseed \
    ResponseInfo RestoreAction Result RolloverButtonBorder RootLayout RunElement SERVICE_FORMATTED STRING Scope \
    ScrollBar ScrollListener ScrollPaneBorder SecretKeyEntry SectionElement SelectionListener \
    SelectionModelPropertyChangeHandler Separator SequentialGroup Service ShutdownOnFailure ShutdownOnSuccess \
    SignatureValue SimpleEntry SimpleImmutableEntry SingleClickListener SinkChannel SizeAction SmallAttributeSet \
    SortKey SourceChannel SpecialAction SplitPaneBorder SplittableGenerator State StateValue Status \
    StreamableGenerator Style StyledTextAction Subtask SyncMode SystemMenuBar TabSelectionHandler TabbedPaneLayout \
    TableCell TableHeaderBorder TableRow Tag TagAction TextFieldBorder TitlePaneLayout TitledBorderUIResource \
    ToggleButtonBorder ToggleButtonModel ToolBarBorder ToolBarContListener ToolBarFocusListener TrackListener \
    TransferSupport TreeCancelEditingAction TreeControlIcon TreeExpansionHandler TreeFolderIcon TreeHomeAction \
    TreeIncrementAction TreeLeafIcon TreeModelHandler TreePageAction TreeSelectionHandler TreeSelectionRedirector \
    TreeToggleAction TreeTraverseAction TrustedCertificateEntry Type UIResource URL UncaughtExceptionHandler \
    UnderlineAction UnknownTag UpdateAction UsesDirective VSBChangeListener VarHandleDesc Version \
    VerticalDragController ViewListener ViewportChangeHandler WinListener WindowTranslucency WriteLock \
    XPathResultType";

/// The types that no file has to import.
const OF_LANGUAGE: &str = "\
    AbstractMethodError Appendable ArithmeticException ArrayIndexOutOfBoundsException ArrayStoreException \
    AssertionError AutoCloseable Boolean BootstrapMethodError Byte CharSequence Character Class \
    ClassCastException ClassCircularityError ClassFormatError ClassLoader ClassNotFoundException ClassValue \
    CloneNotSupportedException Cloneable Comparable Deprecated Double Enum EnumConstantNotPresentException Error \
    Exception ExceptionInInitializerError Float FunctionalInterface IllegalAccessError IllegalAccessException \
    IllegalArgumentException IllegalCallerException IllegalMonitorStateException IllegalStateException \
    IllegalThreadStateException IncompatibleClassChangeError IndexOutOfBoundsException InheritableThreadLocal \
    InstantiationError InstantiationException Integer InternalError InterruptedException Iterable \
    LayerInstantiationException LinkageError Long MatchException Math Module ModuleLayer \
    NegativeArraySizeException NoClassDefFoundError NoSuchFieldError NoSuchFieldException NoSuchMethodError \
    NoSuchMethodException NullPointerException Number NumberFormatException Object OutOfMemoryError Override \
    Package Process ProcessBuilder ProcessHandle Readable Record ReflectiveOperationException Runnable Runtime \
    RuntimeException RuntimePermission SafeVarargs ScopedValue SecurityException SecurityManager Short \
    StackOverflowError StackTraceElement StackWalker StrictMath String StringBuffer StringBuilder \
    StringIndexOutOfBoundsException StringTemplate SuppressWarnings System Thread ThreadDeath ThreadGroup \
    ThreadLocal Throwable TypeNotPresentException UnknownError UnsatisfiedLinkError UnsupportedClassVersionError \
    UnsupportedOperationException VerifyError VirtualMachineError Void WrongThreadException boolean byte char \
    double float int long short void";

/// The same for Kotlin, which knows those of Java too, and for Groovy.
const OF_KOTLIN: &str = "\
    Annotation AnnotationRetention AnnotationTarget Any Array ArrayDeque ArrayList BooleanArray BuilderInference \
    ByteArray Char CharArray CharCategory CharProgression CharRange CharacterCodingException Charsets \
    ClosedFloatingPointRange ClosedRange Collection Comparator ConcurrentModificationException \
    DeepRecursiveFunction DeepRecursiveScope DeprecatedSinceKotlin DeprecationLevel DoubleArray DslMarker \
    ExperimentalMultiplatform ExperimentalStdlibApi ExperimentalSubclassOptIn ExperimentalUnsignedTypes \
    ExtensionFunctionType FileAlreadyExistsException FileSystemException FileTreeWalk FileWalkDirection \
    FloatArray Function Grouping HashMap HashSet HexFormat IndexedValue Int IntArray IntProgression IntRange \
    Iterator JvmDefault JvmDefaultWithCompatibility JvmDefaultWithoutCompatibility JvmField JvmInline \
    JvmMultifileClass JvmName JvmOverloads JvmRecord JvmRepeatable JvmStatic JvmSuppressWildcards JvmSynthetic \
    JvmWildcard KotlinNullPointerException KotlinVersion Lazy LazyThreadSafetyMode LinkedHashMap LinkedHashSet \
    List ListIterator LongArray LongProgression LongRange Map MatchGroup MatchGroupCollection \
    MatchNamedGroupCollection MatchResult Metadata MustBeDocumented MutableCollection MutableIterable \
    MutableIterator MutableList MutableListIterator MutableMap MutableSet NoSuchElementException \
    NoSuchFileException NoWhenBranchMatchedException NotImplementedError Nothing OnErrorAction OpenEndRange OptIn \
    OptionalExpectation OverloadResolutionByLambdaReturnType Pair ParameterName PublishedApi PurelyImplements \
    RandomAccess Regex RegexOption Repeatable ReplaceWith RequiresOptIn Result Retention Sequence SequenceScope \
    Set ShortArray SinceKotlin Strictfp SubclassOptInRequired Suppress Synchronized Target Throws Transient \
    Triple Typography UByte UByteArray UInt UIntArray UIntProgression UIntRange ULong ULongArray ULongProgression \
    ULongRange UShort UShortArray UninitializedPropertyAccessException Unit UnsafeVariance Volatile";
const OF_GROOVY: &str = "\
    AntBuilder BigDecimal BigInteger Binding BuilderSupport Category Closure ConfigObject ConfigSlurper Delegate \
    DelegatesTo EmptyRange Eval Expando ExpandoMetaClass FactoryBuilderSupport GString Grab GrabConfig \
    GrabExclude GrabResolver Grapes GroovyClassLoader GroovyCodeSource GroovyInterceptable GroovyObject \
    GroovyObjectSupport GroovyRuntimeException GroovyShell GroovySystem IntRange Lazy MapWithDefault Mapped \
    MetaClass MetaClassRegistry MetaMethod MetaProperty MissingClassException MissingFieldException \
    MissingMethodException MissingPropertyException Mixin NamedParam NamedParams NamedVariant Newify Node \
    NodeBuilder NodeList NumberRange ObjectRange ObservableList ObservableMap ObservableSet OrderBy Permutations \
    PropertyValue Proxy Range ReadOnlyPropertyException Reference Script Sequence Singleton SpreadMap Trait Tuple \
    Tuple0 Tuple1 Tuple2 Tuple3 Tuple4 Vetoable Writable XmlParser XmlSlurper def var";

/// The types of the packages of Java that are imported with all there is in them.
const OF_PACKAGES: &str = "\
    AWTError AWTEvent AWTEventListener AWTEventListenerProxy AWTEventMulticaster AWTException AWTKeyStroke \
    AWTPermission AbstractAction AbstractBorder AbstractButton AbstractCellEditor AbstractCollection \
    AbstractExecutorService AbstractLayoutCache AbstractList AbstractListModel AbstractMap \
    AbstractOwnableSynchronizer AbstractQueue AbstractQueuedLongSynchronizer AbstractQueuedSynchronizer \
    AbstractSequentialList AbstractSet AbstractSpinnerModel AbstractTableModel AccessDeniedException AccessFlag \
    AccessMode AccessibleObject Action ActionEvent ActionListener ActionMap ActiveEvent Adjustable \
    AdjustmentEvent AdjustmentListener AlphaComposite AncestorEvent AncestorListener AnnotatedArrayType \
    AnnotatedElement AnnotatedParameterizedType AnnotatedType AnnotatedTypeVariable AnnotatedWildcardType \
    Annotation AnnotationFormatError AnnotationTypeMismatchException Array ArrayBlockingQueue ArrayDeque \
    ArrayList Arrays AtomicBoolean AtomicInteger AtomicIntegerArray AtomicIntegerFieldUpdater AtomicLong \
    AtomicLongArray AtomicLongFieldUpdater AtomicMarkableReference AtomicMoveNotSupportedException \
    AtomicReference AtomicReferenceArray AtomicReferenceFieldUpdater AtomicStampedReference \
    AttributedCharacterIterator AttributedString Authenticator Base64 BaseStream BasicStroke BatchUpdateException \
    BevelBorder BiConsumer BiFunction BiPredicate Bidi BigDecimal BigInteger BinaryOperator BindException BitSet \
    Blob BlockingDeque BlockingQueue BooleanSupplier Border BorderFactory BorderLayout BoundedRangeModel Box \
    BoxLayout BreakIterator BrokenBarrierException BufferCapabilities BufferedInputStream BufferedOutputStream \
    BufferedReader BufferedWriter Button ButtonGroup ButtonModel ByteArrayInputStream ByteArrayOutputStream \
    CacheRequest CacheResponse Calendar Callable CallableStatement CancellationException Canvas CardLayout \
    CaretEvent CaretListener CellEditor CellEditorListener CellRendererPane ChangeEvent ChangeListener \
    CharArrayReader CharArrayWriter CharConversionException CharacterIterator Checkbox CheckboxGroup \
    CheckboxMenuItem Choice ChoiceFormat ClassFileFormatVersion ClientInfoStatus Clob Clock Closeable \
    ClosedDirectoryStreamException ClosedFileSystemException ClosedWatchServiceException CollationElementIterator \
    CollationKey Collator Collection Collections Collector Collectors Color ComboBoxEditor ComboBoxModel \
    CompactNumberFormat Comparator CompletableFuture CompletionException CompletionService CompletionStage \
    Component ComponentAdapter ComponentEvent ComponentInputMap ComponentListener ComponentOrientation Composite \
    CompositeContext CompoundBorder ConcurrentHashMap ConcurrentLinkedDeque ConcurrentLinkedQueue ConcurrentMap \
    ConcurrentModificationException ConcurrentNavigableMap ConcurrentSkipListMap ConcurrentSkipListSet Condition \
    ConnectException Connection ConnectionBuilder Console Constructor Consumer Container ContainerAdapter \
    ContainerEvent ContainerListener ContainerOrderFocusTraversalPolicy ContentHandler ContentHandlerFactory \
    CookieHandler CookieManager CookiePolicy CookieStore CopyOnWriteArrayList CopyOnWriteArraySet CopyOption \
    CountDownLatch CountedCompleter Currency Cursor CyclicBarrier DataInput DataInputStream DataOutput \
    DataOutputStream DataTruncation DatabaseMetaData DatagramPacket DatagramSocket DatagramSocketImpl \
    DatagramSocketImplFactory Date DateFormat DateFormatSymbols DateTimeException DayOfWeek DebugGraphics \
    DecimalFormat DecimalFormatSymbols DefaultBoundedRangeModel DefaultButtonModel DefaultCellEditor \
    DefaultComboBoxModel DefaultDesktopManager DefaultFocusManager DefaultFocusTraversalPolicy \
    DefaultKeyboardFocusManager DefaultListCellRenderer DefaultListModel DefaultListSelectionModel \
    DefaultMutableTreeNode DefaultRowSorter DefaultSingleSelectionModel DefaultTableCellRenderer \
    DefaultTableColumnModel DefaultTableModel DefaultTreeCellEditor DefaultTreeCellRenderer DefaultTreeModel \
    DefaultTreeSelectionModel DelayQueue Delayed Deque Desktop DesktopManager Dialog Dictionary Dimension \
    DirectoryIteratorException DirectoryNotEmptyException DirectoryStream DisplayMode DocumentEvent \
    DocumentListener Documented DoubleAccumulator DoubleAdder DoubleBinaryOperator DoubleConsumer DoubleFunction \
    DoublePredicate DoubleStream DoubleSummaryStatistics DoubleSupplier DoubleToIntFunction DoubleToLongFunction \
    DoubleUnaryOperator Driver DriverAction DriverManager DriverPropertyInfo DropMode \
    DuplicateFormatFlagsException Duration EOFException ElementType EmptyBorder EmptyStackException EnumMap \
    EnumSet Enumeration EtchedBorder Event EventListener EventListenerList EventListenerProxy EventObject \
    EventQueue Exchanger Executable ExecutionException Executor ExecutorCompletionService ExecutorService \
    Executors ExpandVetoException Externalizable Field FieldPosition File FileAlreadyExistsException \
    FileDescriptor FileDialog FileFilter FileInputStream FileNameMap FileNotFoundException FileOutputStream \
    FilePermission FileReader FileStore FileSystem FileSystemAlreadyExistsException FileSystemException \
    FileSystemLoopException FileSystemNotFoundException FileSystems FileVisitOption FileVisitResult FileVisitor \
    FileWriter FilenameFilter Files FilterInputStream FilterOutputStream FilterReader FilterWriter \
    FixedHeightLayoutCache Flow FlowLayout Flushable FocusAdapter FocusEvent FocusListener FocusManager \
    FocusTraversalPolicy Font FontFormatException FontMetrics ForkJoinPool ForkJoinTask ForkJoinWorkerThread \
    Format FormatFlagsConversionMismatchException FormatProcessor Formattable FormattableFlags Formatter \
    FormatterClosedException Frame Function Future FutureTask GenericArrayType GenericDeclaration \
    GenericSignatureFormatError GradientPaint Graphics Graphics2D GraphicsConfigTemplate GraphicsConfiguration \
    GraphicsDevice GraphicsEnvironment GrayFilter GregorianCalendar GridBagConstraints GridBagLayout \
    GridBagLayoutInfo GridLayout GroupLayout HashMap HashSet Hashtable HeadlessException HexFormat \
    HierarchyBoundsAdapter HierarchyBoundsListener HierarchyEvent HierarchyListener HttpCookie HttpRetryException \
    HttpURLConnection HyperlinkEvent HyperlinkListener IDN IOError IOException Icon IdentityHashMap \
    IllegalComponentStateException IllegalFormatCodePointException IllegalFormatConversionException \
    IllegalFormatException IllegalFormatFlagsException IllegalFormatPrecisionException \
    IllegalFormatWidthException IllformedLocaleException Image ImageCapabilities ImageIcon \
    InaccessibleObjectException IncompleteAnnotationException Inet4Address Inet6Address InetAddress \
    InetSocketAddress Inherited InputEvent InputMap InputMethodEvent InputMethodListener InputMismatchException \
    InputStream InputStreamReader InputVerifier Insets Instant InstantSource IntBinaryOperator IntConsumer \
    IntFunction IntPredicate IntStream IntSummaryStatistics IntSupplier IntToDoubleFunction IntToLongFunction \
    IntUnaryOperator InterfaceAddress InternalFrameAdapter InternalFrameEvent InternalFrameFocusTraversalPolicy \
    InternalFrameListener InterruptedIOException InvalidClassException InvalidObjectException \
    InvalidPathException InvalidPropertiesFormatException InvocationEvent InvocationHandler \
    InvocationTargetException ItemEvent ItemListener ItemSelectable Iterator JApplet JButton JCheckBox \
    JCheckBoxMenuItem JColorChooser JComboBox JComponent JDBCType JDesktopPane JDialog JEditorPane JFileChooser \
    JFormattedTextField JFrame JInternalFrame JLabel JLayer JLayeredPane JList JMenu JMenuBar JMenuItem \
    JOptionPane JPanel JPasswordField JPopupMenu JProgressBar JRadioButton JRadioButtonMenuItem JRootPane \
    JScrollBar JScrollPane JSeparator JSlider JSpinner JSplitPane JTabbedPane JTable JTableHeader JTextArea \
    JTextField JTextPane JToggleButton JToolBar JToolTip JTree JViewport JWindow JarURLConnection JobAttributes \
    KeyAdapter KeyEvent KeyEventDispatcher KeyEventPostProcessor KeyListener KeyStroke KeyboardFocusManager Label \
    LayoutFocusTraversalPolicy LayoutManager LayoutManager2 LayoutStyle LineBorder LineNumberInputStream \
    LineNumberReader LinearGradientPaint LinkOption LinkPermission LinkedBlockingDeque LinkedBlockingQueue \
    LinkedHashMap LinkedHashSet LinkedList LinkedTransferQueue List ListCellRenderer ListDataEvent \
    ListDataListener ListIterator ListModel ListResourceBundle ListSelectionEvent ListSelectionListener \
    ListSelectionModel LocalDate LocalDateTime LocalTime Locale Lock LockSupport LongAccumulator LongAdder \
    LongBinaryOperator LongConsumer LongFunction LongPredicate LongStream LongSummaryStatistics LongSupplier \
    LongToDoubleFunction LongToIntFunction LongUnaryOperator LookAndFeel MalformedParameterizedTypeException \
    MalformedParametersException MalformedURLException Map MatchResult Matcher MathContext MatteBorder \
    MediaTracker Member Menu MenuBar MenuComponent MenuContainer MenuDragMouseEvent MenuDragMouseListener \
    MenuElement MenuEvent MenuItem MenuKeyEvent MenuKeyListener MenuListener MenuSelectionManager MenuShortcut \
    MessageFormat Method MissingFormatArgumentException MissingFormatWidthException MissingResourceException \
    Modifier Month MonthDay MouseAdapter MouseEvent MouseInfo MouseInputAdapter MouseInputListener MouseListener \
    MouseMotionAdapter MouseMotionListener MouseWheelEvent MouseWheelListener MulticastSocket \
    MultipleGradientPaint MutableComboBoxModel MutableTreeNode NClob Native NavigableMap NavigableSet \
    NetPermission NetworkInterface NoRouteToHostException NoSuchElementException NoSuchFileException Normalizer \
    NotActiveException NotDirectoryException NotLinkException NotSerializableException NumberFormat \
    ObjDoubleConsumer ObjIntConsumer ObjLongConsumer ObjectInput ObjectInputFilter ObjectInputStream \
    ObjectInputValidation ObjectOutput ObjectOutputStream ObjectStreamClass ObjectStreamConstants \
    ObjectStreamException ObjectStreamField Objects Observable Observer OffsetDateTime OffsetTime OpenOption \
    Optional OptionalDataException OptionalDouble OptionalInt OptionalLong OutputStream OutputStreamWriter \
    OverlayLayout PageAttributes Paint PaintContext PaintEvent Painter Panel Parameter ParameterMetaData \
    ParameterizedType ParseException ParsePosition PasswordAuthentication Path PathMatcher Paths Pattern \
    PatternSyntaxException Period Phaser PipedInputStream PipedOutputStream PipedReader PipedWriter Point \
    PointerInfo Polygon Popup PopupFactory PopupMenu PopupMenuEvent PopupMenuListener PortUnreachableException \
    Predicate PreparedStatement PrimitiveIterator PrintGraphics PrintJob PrintStream PrintWriter \
    PriorityBlockingQueue PriorityQueue ProgressMonitor ProgressMonitorInputStream Properties PropertyPermission \
    PropertyResourceBundle ProtocolException ProtocolFamily ProviderMismatchException ProviderNotFoundException \
    Proxy ProxySelector PseudoColumnUsage PushbackInputStream PushbackReader Queue RadialGradientPaint Random \
    RandomAccess RandomAccessFile ReadOnlyFileSystemException ReadWriteLock Reader RecordComponent Rectangle \
    RecursiveAction RecursiveTask ReentrantLock ReentrantReadWriteLock Ref ReflectPermission \
    RejectedExecutionException RejectedExecutionHandler Renderer RenderingHints RepaintManager Repeatable \
    ResourceBundle ResponseCache ResultSet ResultSetMetaData Retention RetentionPolicy Robot RootPaneContainer \
    RoundingMode RowFilter RowId RowIdLifetime RowMapper RowSorter RowSorterEvent RowSorterListener \
    RuleBasedCollator RunnableFuture RunnableScheduledFuture SQLClientInfoException SQLData SQLDataException \
    SQLException SQLFeatureNotSupportedException SQLInput SQLIntegrityConstraintViolationException \
    SQLInvalidAuthorizationSpecException SQLNonTransientConnectionException SQLNonTransientException SQLOutput \
    SQLPermission SQLRecoverableException SQLSyntaxErrorException SQLTimeoutException \
    SQLTransactionRollbackException SQLTransientConnectionException SQLTransientException SQLType SQLWarning \
    SQLXML Savepoint Scanner ScheduledExecutorService ScheduledFuture ScheduledThreadPoolExecutor ScrollPane \
    ScrollPaneAdjustable ScrollPaneConstants ScrollPaneLayout Scrollable Scrollbar SecondaryLoop \
    SecureCacheResponse SecureDirectoryStream Semaphore SequenceInputStream SequencedCollection SequencedMap \
    SequencedSet Serial Serializable SerializablePermission ServerSocket ServiceConfigurationError ServiceLoader \
    Set Shape ShardingKey ShardingKeyBuilder SimpleDateFormat SimpleFileVisitor SimpleTimeZone \
    SingleSelectionModel SizeRequirements SizeSequence Socket SocketAddress SocketException SocketImpl \
    SocketImplFactory SocketOption SocketOptions SocketPermission SocketTimeoutException SoftBevelBorder \
    SortOrder SortedMap SortedSet SortingFocusTraversalPolicy SpinnerDateModel SpinnerListModel SpinnerModel \
    SpinnerNumberModel SplashScreen Spliterator Spliterators SplittableRandom Spring SpringLayout Stack \
    StampedLock StandardCopyOption StandardOpenOption StandardProtocolFamily StandardSocketOptions \
    StandardWatchEventKinds Statement Stream StreamCorruptedException StreamSupport StreamTokenizer \
    StringBufferInputStream StringCharacterIterator StringJoiner StringReader StringTokenizer StringWriter Stroke \
    StrokeBorder Struct StructureViolationException StructuredTaskScope SubmissionPublisher Supplier \
    SwingConstants SwingContainer SwingPropertyChangeSupport SwingUtilities SwingWorker SyncFailedException \
    SynchronousQueue SystemColor SystemTray TableCellEditor TableCellRenderer TableColumn TableColumnModel \
    TableColumnModelEvent TableColumnModelListener TableModel TableModelEvent TableModelListener TableRowSorter \
    TableStringConverter Target Taskbar TextArea TextComponent TextEvent TextField TextListener TexturePaint \
    ThreadFactory ThreadLocalRandom ThreadPoolExecutor Time TimeUnit TimeZone TimeoutException Timer TimerTask \
    Timestamp TitledBorder ToDoubleBiFunction ToDoubleFunction ToIntBiFunction ToIntFunction ToLongBiFunction \
    ToLongFunction TooManyListenersException ToolTipManager Toolkit TransferHandler TransferQueue Transparency \
    TrayIcon TreeCellEditor TreeCellRenderer TreeExpansionEvent TreeExpansionListener TreeMap TreeModel \
    TreeModelEvent TreeModelListener TreeNode TreePath TreeSelectionEvent TreeSelectionListener \
    TreeSelectionModel TreeSet TreeWillExpandListener Type TypeVariable Types UIClientPropertyKey UIDefaults \
    UIManager URI URISyntaxException URL URLClassLoader URLConnection URLDecoder URLEncoder URLPermission \
    URLStreamHandler URLStreamHandlerFactory UTFDataFormatException UUID UnaryOperator UncheckedIOException \
    UndeclaredThrowableException UndoableEditEvent UndoableEditListener UnixDomainSocketAddress \
    UnknownFormatConversionException UnknownFormatFlagsException UnknownHostException UnknownServiceException \
    UnsupportedEncodingException UnsupportedLookAndFeelException VariableHeightLayoutCache Vector ViewportLayout \
    WatchEvent WatchKey WatchService Watchable WeakHashMap WildcardType Window WindowAdapter WindowConstants \
    WindowEvent WindowFocusListener WindowListener WindowStateListener Wrapper WriteAbortedException Writer Year \
    YearMonth ZoneId ZoneOffset ZonedDateTime";

/// The fields that classes of Java may inherit from others of Java: of those with names of up to 16 letters that are not
/// all capitals, leaving out what draws and what is about databases.
const FIELDS: &str = "\
    a accessibleName accessibleParent actionCommand actionListener actionName active addTag addrType address addrs \
    alignment allHtmlFlavor allowsChildren alreadyNotified alreadyNotifieds altName altNameCtx alternateAddTag \
    anchor appRandom applet archeight arcwidth areFieldsSet areNew arg array attrID attributes autoResizeMode b \
    backBuffers backingStore bandOffsets bank bankIndices banks base baseWireHandle bevelType bigEndian black \
    blockIncrement blue body border bottom bounds buf buffer buttons byteLength bytesTransferred calendar canEdit \
    caps catchExceptions cellEditor cellRenderer changeEvent changeInfo changeListener changeSupport channel \
    channels charAttr childAlloc childIndices childValue children chunkLength classFactory className classname \
    clickCount closable closedIcon colHead color column columnHeader columnMargin columnModel columnWeights \
    columnWidths component compoundEdit comptable connected consumed consumer contentPane contents context \
    continuousLayout copy count crc criticality ctrlx ctrlx1 ctrlx2 ctrly ctrly1 ctrly2 cyan darkGray data \
    dataBuffer dataModel dataType dataVector dbgTag def defaultButton defaultInitCtx defaults delegate description \
    desktopIcon destHeight destWidth detail digest dividerSize divisionType doInput doOutput downstream \
    draggedColumn draggedDistance drawBuffer drawVBuffer dtd editable editingColumn editingComponent \
    editingContainer editingIcon editingRow editor editorComp editorComponent edits element elementCount \
    elementData elementHash elementInfo elements enabled encodedParams encoding endIndex engineScope entityHash \
    environment eof eos errorCode errorWriter etchType event evt extent fd fields fileManager fileObject fill \
    firstColumn firstLineIndent firstRow font format frameIcon frameLength framePos frameRate frameSize fromIndex \
    glassPane global globalScope gotDefault gray green gridColor gridheight gridwidth gridx gridy group h \
    hasChildren hasFocus head headerRenderer headerValue height highlight highlightInner highlightOuter \
    hostEncoding hostnameVerifier hsb hsbPolicy html icon iconable id identifier ifModifiedSince imageFlavor in \
    inf initialValue inputValue insets insideBorder ipadx ipady isClosed isEditable isIcon isMaximum isReplacing \
    isResizable isSelected isSet isTimeSet isViewSizeSet isindex itemListener key kind labelFor largeModel \
    lastAlloc lastColumn lastPath lastRow lastValidOffset layeredPane layoutInfo layoutPool layoutSpan leadIndex \
    leadPath leadRow leafIcon left leftComponent len length lightGray lineColor linkExplanation linkResolvedName \
    linkResolvedObj listenerList listeners loadedChildren localPort localport location locator lock lowerLeft \
    lowerRight magenta majorTickSpacing map mark markedPos marklimit markpos maxWidth maximizable maximum \
    maximumRowCount menuBar message messageType meta method metrics minWidth minX minY minimum minorTickSpacing \
    mnemonic modCount model modelIndex modifiers myProps mySyntax name nested newAttributes newBinding newNode \
    newmodel noFocusBorder nodeDimensions note notifier notifyAction npoints numBands numBanks numBuffers \
    numDataElements numberFormat nval object offset offsets oldBinding openIcon optionType options orange ordered \
    orientation origmodel out outpixbuf outsideBorder owner p packagePrefix paintBorder paintString param \
    parameters parent parentTag parseBuffer path pathSeparator paths pcdata pink pixelStride pixel_bits \
    plainTextFlavor pointSize popupListener port pos postState preState predefined preferred processingEnv program \
    progressString reader realEditor realSource red ref relations remainingName remainingNewName renderer \
    resizable resizingAllowed resizingColumn resolution resolvedName resolvedObj responseCode responseMessage \
    right rightComponent root rootException rootPane rootVisible roundedCorners rowHead rowHeader rowHeight \
    rowHeights rowMapper rowMargin rowWeights runnable sampleModel sampleRate sampleSizeInBits scanlineStride \
    scrollUnderway scrollsOnExpand selected selection selectionMode selectionModel selectionValues separator \
    separatorChar serialVersionUID server shadow shadowInner shadowOuter sharedInstance showsRootHandles size \
    sliderModel snapToTicks source sources srcHeight srcWidth srccols srcrows start startIndex state stateMask \
    states strategy strict stringFlavor style sval tabPlacement table tableColumns tableHeader target text \
    textListener thickness tileIcon time timer title titleColor titleFont titlePosition toIndex toggleClickCount \
    top totalColumnWidth tracker tracks transferType transparency tree treeModel ttype type ui undoRedoName \
    unitIncrement updateLevel upperLeft upperRight uri url useCaches userObject value values viewPort viewport \
    visibleRowCount volume vsb vsbPolicy wantsInput weightx weighty when white width writer written x x1 x2 \
    xpoints y y1 y2 yellow ypoints";

/// Whether a word is in a list of them that is sorted.
fn holds(list: &str, word: &str) -> bool {
    let mut left = list;
    while !left.is_empty() {
        let start = left[..left.len() / 2].rfind(' ').map_or(0, |at| at + 1);
        let end = left[start..].find(' ').map_or(left.len(), |at| start + at);
        match left[start..end].cmp(word) {
            Ordering::Equal => return true,
            Ordering::Less => left = left.get(end + 1..).unwrap_or(""),
            Ordering::Greater => left = &left[..start.saturating_sub(1)],
        }
    }
    false
}

fn last(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

/// Whether every object has a member of this name.
pub(super) fn has_every_object(name: &str) -> bool {
    holds(OBJECT, name)
}

pub(super) fn has_every_value(name: &str) -> bool {
    holds(FOR_ALL, name)
}

/// Whether what inherits from a type of Java may know a type by this name from there.
pub(super) fn is_inner(name: &str) -> bool {
    name.starts_with("Accessible") || holds(INNER, name)
}

/// Whether each file of a language knows a type by this name.
pub(super) fn is_of_language(tongue: Tongue, name: &str) -> bool {
    holds(OF_LANGUAGE, name)
        || match tongue {
            Tongue::Java => false,
            Tongue::Kotlin => holds(OF_KOTLIN, name),
            Tongue::Groovy => holds(OF_GROOVY, name) || is_of_packages(name),
        }
}

pub(super) fn is_of_packages(name: &str) -> bool {
    holds(OF_PACKAGES, name)
}

/// The packages whose types a language knows without an import.
pub(super) fn packages(tongue: Tongue) -> &'static [&'static str] {
    match tongue {
        Tongue::Java => &["java.lang"],
        Tongue::Kotlin => {
            &["kotlin", "kotlin.annotation", "kotlin.collections", "kotlin.io", "kotlin.text", "java.lang"]
        }
        Tongue::Groovy => &["java.lang", "java.util", "java.io", "java.net", "groovy.lang", "groovy.util"],
    }
}

/// Whether a language calls functions of this name without it: `a + b`, `for (a in b)`, `val (a, b) = c`.
pub(super) fn is_called_by(tongue: Tongue, name: &str) -> bool {
    match tongue {
        Tongue::Java => false,
        Tongue::Kotlin => {
            let part = name.strip_prefix("component").unwrap_or("");
            holds(BY_KOTLIN, name) || (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        }
        Tongue::Groovy => holds(BY_GROOVY, name),
    }
}

/// Whether a type of Java may have a field of this name.
pub(super) fn may_have_field(path: &str, name: &str) -> bool {
    may_have(path, name) && (name.starts_with(char::is_uppercase) || holds(FIELDS, name))
}

/// Whether a type of Java may have a member of this name.
pub(super) fn may_have(path: &str, name: &str) -> bool {
    let last = last(path);
    let Some((_, members)) = TYPES.iter().find(|t| t.0 == last) else {
        // One of those has only functions that are called when something happens.
        return !last.ends_with("Listener");
    };
    let is_accessor = |member: &str| {
        let rest = member.strip_prefix("get").or_else(|| member.strip_prefix("set"));
        rest.is_some_and(|rest| rest.eq_ignore_ascii_case(name))
    };
    members.split(' ').any(|member| member == name || is_accessor(member))
}

pub(super) fn is_plain(function: &str) -> bool {
    holds(PLAIN, function) || function.ends_with("Listener")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_word_of_a_list_is_found_and_no_other() {
        let lists = [
            OBJECT,
            THROWABLE,
            PLAIN,
            FOR_ALL,
            BY_KOTLIN,
            BY_GROOVY,
            INNER,
            OF_LANGUAGE,
            OF_KOTLIN,
            OF_GROOVY,
            OF_PACKAGES,
            FIELDS,
        ];
        for list in lists.into_iter().chain(TYPES.iter().map(|of| of.1)) {
            for word in list.split_ascii_whitespace() {
                assert!(list.is_ascii() && holds(list, word), "{word}");
                assert!(!holds(list, &format!("{word}~")) && !holds(list, &format!("~{word}")), "{word}");
            }
            assert!(!holds(list, "") && !holds(list, "!") && !holds(list, "~"));
        }
    }
}
