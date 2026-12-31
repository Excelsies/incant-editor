//! What is known of a few types of the libraries that nearly every project uses. A class may inherit from one of them, or
//! a function without a name be given to one of their functions, and names in it mean what is around it all the same.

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
    AssertionError AutoCloseable Boolean BootstrapMethodError Byte CharSequence Character Class ClassCastException \
    ClassCircularityError ClassFormatError ClassLoader ClassNotFoundException ClassValue CloneNotSupportedException \
    Cloneable Comparable Double Enum EnumConstantNotPresentException Error Exception ExceptionInInitializerError \
    Float IllegalAccessError IllegalAccessException IllegalArgumentException IllegalCallerException \
    IllegalMonitorStateException IllegalStateException IllegalThreadStateException IncompatibleClassChangeError \
    IndexOutOfBoundsException InheritableThreadLocal InstantiationError InstantiationException Integer InternalError \
    InterruptedException Iterable LayerInstantiationException LinkageError Long Math NegativeArraySizeException \
    NoClassDefFoundError NoSuchFieldError NoSuchFieldException NoSuchMethodError NoSuchMethodException \
    NullPointerException Number NumberFormatException Object OutOfMemoryError Override Package Process ProcessHandle \
    Readable Record ReflectiveOperationException Runnable Runtime RuntimeException SecurityException SecurityManager \
    Short StackOverflowError String StringBuffer StringBuilder StringIndexOutOfBoundsException StringTemplate System \
    Thread ThreadDeath ThreadGroup ThreadLocal Throwable TypeNotPresentException UnknownError UnsatisfiedLinkError \
    UnsupportedClassVersionError UnsupportedOperationException VerifyError VirtualMachineError Void";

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

fn holds(list: &str, word: &str) -> bool {
    list.split(' ').any(|own| own == word)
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

pub(super) fn is_of_language(name: &str) -> bool {
    holds(OF_LANGUAGE, name)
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
