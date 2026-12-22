#import "AttnRoundedText.h"

#import <React/RCTComponentViewFactory.h>
#import <React/RCTConversions.h>
#import <React/RCTConvert.h>
#import <React/RCTMountingTransactionObserving.h>
#import <React/RCTViewComponentView.h>
#import <react/renderer/components/text/ParagraphShadowNode.h>
#import <react/renderer/components/text/TextEffectComponentDescriptor.h>
#import <react/renderer/components/view/ConcreteViewShadowNode.h>
#import <react/renderer/core/ConcreteComponentDescriptor.h>
#import <react/renderer/textlayoutmanager/RCTAttributedTextUtils.h>

using namespace facebook::react;

static const std::string RoundedEffect = "attn-rounded";

extern const char AttnRoundedTextName[] = "AttnRoundedText";
using RoundedTextShadowNode = ConcreteViewShadowNode<AttnRoundedTextName>;

struct RoundedRun {
  NSRange characters;
  folly::dynamic look;
};

static std::vector<RoundedRun> RoundedRuns(const AttributedString &text)
{
  std::vector<RoundedRun> runs;
  const std::vector<TextEffectInfo> *last = nullptr;
  NSUInteger at = 0;
  for (const auto &fragment : text.getFragments()) {
    const NSUInteger length = RCTNSStringFromString(fragment.string).length;
    const auto &effects = fragment.textAttributes.textEffects;
    if (last != nullptr && !effects.empty() && effects == *last) {
      runs.back().characters.length += length;
    } else if (!effects.empty() && effects.back().name == RoundedEffect) {
      runs.push_back({NSMakeRange(at, length), effects.back().props["look"]});
    }
    last = &effects;
    at += length;
  }
  return runs;
}

@interface AttnRoundedTextView : RCTViewComponentView <RCTMountingTransactionObserving>
@end

@implementation AttnRoundedTextView {
  CAShapeLayer *_shape;
}

+ (ComponentDescriptorProvider)componentDescriptorProvider
{
  return concreteComponentDescriptorProvider<ConcreteComponentDescriptor<RoundedTextShadowNode>>();
}

+ (std::vector<ComponentDescriptorProvider>)supplementalComponentDescriptorProviders
{
  return {concreteComponentDescriptorProvider<TextEffectComponentDescriptor>()};
}

- (instancetype)initWithFrame:(CGRect)frame
{
  if (self = [super initWithFrame:frame]) {
    _props = std::make_shared<const ViewProps>();
    _shape = [CAShapeLayer layer];
    _shape.zPosition = -1;
    _shape.actions = @{@"path" : NSNull.null, @"fillColor" : NSNull.null};
    [self.layer addSublayer:_shape];
  }
  return self;
}

- (void)prepareForRecycle
{
  [super prepareForRecycle];
  _shape.path = nil;
}

- (void)mountingTransactionDidMount:(const MountingTransaction &)transaction
               withSurfaceTelemetry:(const SurfaceTelemetry &)surfaceTelemetry
{
  for (const auto &mutation : transaction.getMutations()) {
    const bool shows = mutation.type == ShadowViewMutation::Insert || mutation.type == ShadowViewMutation::Update;
    if (shows && mutation.parentTag == self.tag &&
        mutation.newChildShadowView.componentHandle == ParagraphShadowNode::Handle()) {
      [self drawBehind:mutation.newChildShadowView];
    }
  }
}

- (void)drawBehind:(const ShadowView &)paragraph
{
  const auto &data = std::static_pointer_cast<const ParagraphShadowNode::ConcreteState>(paragraph.state)->getData();
  const auto runs = RoundedRuns(data.attributedString);
  UIBezierPath *path = [UIBezierPath bezierPath];
  if (!runs.empty()) {
    CGRect frame = RCTCGRectFromRect(paragraph.layoutMetrics.getContentFrame());
    NSTextStorage *text = [[NSTextStorage alloc]
        initWithAttributedString:RCTNSAttributedStringFromAttributedString(data.attributedString)];
    RCTApplyBaselineOffset(text);
    NSTextContainer *container = [[NSTextContainer alloc] initWithSize:frame.size];
    container.lineFragmentPadding = 0;
    container.maximumNumberOfLines = data.paragraphAttributes.maximumNumberOfLines;
    NSLayoutManager *layout = [NSLayoutManager new];
    layout.usesFontLeading = NO;
    [layout addTextContainer:container];
    [text addLayoutManager:layout];
    for (const auto &run : runs) {
      [self addRun:run of:text laidOutBy:layout to:path];
      _shape.fillColor = [RCTConvert UIColor:@(run.look[0].asInt())].CGColor;
    }
    [path applyTransform:CGAffineTransformMakeTranslation(
                             paragraph.layoutMetrics.frame.origin.x + frame.origin.x,
                             paragraph.layoutMetrics.frame.origin.y + frame.origin.y)];
  }
  _shape.contentsScale = paragraph.layoutMetrics.pointScaleFactor;
  _shape.path = path.CGPath;
}

- (void)addRun:(const RoundedRun &)run
            of:(NSTextStorage *)text
     laidOutBy:(NSLayoutManager *)layout
            to:(UIBezierPath *)path
{
  const CGFloat radius = run.look[1].asDouble();
  const CGFloat above = run.look[2].asDouble();
  __block CGFloat ascender = 0;
  __block CGFloat descender = 0;
  [text enumerateAttribute:NSFontAttributeName
                   inRange:run.characters
                   options:0
                usingBlock:^(UIFont *font, NSRange, BOOL *) {
                  ascender = MAX(ascender, font.ascender);
                  descender = MIN(descender, font.descender);
                }];
  const NSRange glyphs = [layout glyphRangeForCharacterRange:run.characters actualCharacterRange:nil];
  [layout enumerateLineFragmentsForGlyphRange:glyphs
                                   usingBlock:^(CGRect line, CGRect, NSTextContainer *container, NSRange inLine, BOOL *) {
                                     NSRange shown = NSIntersectionRange(glyphs, inLine);
                                     const bool opens = shown.location == glyphs.location;
                                     const bool closes = NSMaxRange(shown) == NSMaxRange(glyphs);
                                     while (!closes && shown.length > 0 &&
                                            [text.string characterAtIndex:[layout characterIndexForGlyphAtIndex:
                                                                                      NSMaxRange(shown) - 1]] == ' ') {
                                       shown.length -= 1;
                                     }
                                     if (shown.length == 0) {
                                       return;
                                     }
                                     const CGRect across = [layout boundingRectForGlyphRange:shown
                                                                             inTextContainer:container];
                                     const CGFloat baseline =
                                         line.origin.y + [layout locationForGlyphAtIndex:shown.location].y;
                                     const UIRectCorner corners =
                                         (opens ? UIRectCornerTopLeft | UIRectCornerBottomLeft : 0) |
                                         (closes ? UIRectCornerTopRight | UIRectCornerBottomRight : 0);
                                     [path appendPath:[UIBezierPath
                                                          bezierPathWithRoundedRect:CGRectMake(
                                                                                        across.origin.x,
                                                                                        baseline - ascender - above,
                                                                                        across.size.width,
                                                                                        ascender - descender + 2 * above)
                                                                  byRoundingCorners:corners
                                                                        cornerRadii:CGSizeMake(radius, radius)]];
                                   }];
}

@end

void AttnRegisterRoundedText(void)
{
  [RCTComponentViewFactory.currentComponentViewFactory registerComponentViewClass:AttnRoundedTextView.class];
}
