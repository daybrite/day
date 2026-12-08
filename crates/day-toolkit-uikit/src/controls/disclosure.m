// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

#import <UIKit/UIKit.h>
#import <math.h>

// A settings-row disclosure outside a collection view. The caption's layout never depends
// on the indicator's angle. One UIButton supplies the entire hit target and accessibility element.
@interface DayDisclosureHeader : UIButton
@property(nonatomic, strong) UILabel *caption;
@property(nonatomic, strong) UIImageView *indicator;
@property(nonatomic) BOOL expanded;
@property(nonatomic) UIUserInterfaceLayoutDirection indicatorDirection;
@end

@implementation DayDisclosureHeader
- (instancetype)initWithFrame:(CGRect)frame {
    if ((self = [super initWithFrame:frame])) {
        _caption = [[UILabel alloc] init];
        _caption.font = [UIFont preferredFontForTextStyle:UIFontTextStyleBody];
        _caption.adjustsFontForContentSizeCategory = YES;
        _caption.numberOfLines = 0;
        _caption.isAccessibilityElement = NO;
        [self addSubview:_caption];

        UIImageSymbolConfiguration *symbol = [UIImageSymbolConfiguration configurationWithTextStyle:UIFontTextStyleFootnote
                                                                                              scale:UIImageSymbolScaleMedium];
        symbol = [symbol configurationByApplyingConfiguration:[UIImageSymbolConfiguration configurationWithWeight:UIImageSymbolWeightSemibold]];
        _indicator = [[UIImageView alloc] initWithImage:[UIImage systemImageNamed:@"chevron.down" withConfiguration:symbol]];
        _indicator.adjustsImageSizeForAccessibilityContentSizeCategory = YES;
        _indicator.tintColor = UIColor.labelColor;
        _indicator.contentMode = UIViewContentModeCenter;
        _indicator.isAccessibilityElement = NO;
        [self addSubview:_indicator];
        self.isAccessibilityElement = YES;
    }
    return self;
}

- (CGFloat)indicatorSlot {
    CGSize size = self.indicator.intrinsicContentSize;
    return ceil(MAX(20, MAX(size.width, size.height)));
}

- (CGSize)sizeThatFits:(CGSize)proposal {
    CGFloat reserved = [self indicatorSlot] + 8;
    CGFloat available = MAX(0, proposal.width - reserved);
    CGSize text = [self.caption sizeThatFits:CGSizeMake(available, CGFLOAT_MAX)];
    return CGSizeMake(ceil(text.width) + reserved, MAX(52, ceil(MAX(text.height, [self indicatorSlot])) + 16));
}

- (void)layoutSubviews {
    [super layoutSubviews];
    CGSize size = self.bounds.size;
    CGFloat slot = MIN(size.width, [self indicatorSlot]);
    BOOL rtl = self.effectiveUserInterfaceLayoutDirection == UIUserInterfaceLayoutDirectionRightToLeft;
    self.caption.frame = CGRectMake(rtl ? slot + 8 : 0, 0, MAX(0, size.width - slot - 8), size.height);
    self.indicator.bounds = CGRectMake(0, 0, slot, slot);
    self.indicator.center = CGPointMake(rtl ? slot / 2 : size.width - slot / 2, size.height / 2);
    if (self.indicatorDirection != self.effectiveUserInterfaceLayoutDirection) {
        [self showExpanded:self.expanded animated:NO];
    }
}

- (void)showExpanded:(BOOL)expanded animated:(BOOL)animated {
    self.expanded = expanded;
    self.indicatorDirection = self.effectiveUserInterfaceLayoutDirection;
    CGFloat angle = expanded ? 0 : (self.indicatorDirection == UIUserInterfaceLayoutDirectionRightToLeft ? M_PI_2 : -M_PI_2);
    void (^rotate)(void) = ^{ self.indicator.transform = CGAffineTransformMakeRotation(angle); };
    if (animated && self.window && !UIAccessibilityIsReduceMotionEnabled()) {
        [UIView animateWithDuration:0.2 delay:0 options:UIViewAnimationOptionBeginFromCurrentState | UIViewAnimationOptionAllowUserInteraction
                         animations:rotate completion:nil];
    } else {
        [UIView performWithoutAnimation:rotate];
    }
    if (@available(iOS 18.0, *)) {
        self.accessibilityExpandedStatus = expanded ? UIAccessibilityExpandedStatusExpanded : UIAccessibilityExpandedStatusCollapsed;
    }
}

- (void)setHighlighted:(BOOL)highlighted {
    [super setHighlighted:highlighted];
    self.caption.alpha = self.indicator.alpha = highlighted ? 0.55 : 1;
}
@end

static void setTitle(DayDisclosureHeader *header, NSString *title) {
    header.caption.text = title;
    header.accessibilityLabel = title;
    [header setNeedsLayout];
}

void *day_uikit_disclosure_new(NSString *title, bool expanded, uint64_t node, void (*pressed)(uint64_t)) {
    DayDisclosureHeader *header = [[DayDisclosureHeader alloc] initWithFrame:CGRectZero];
    setTitle(header, title);
    [header showExpanded:expanded animated:NO];
    [header addAction:[UIAction actionWithHandler:^(__unused UIAction *action) {
        pressed(node);
    }] forControlEvents:UIControlEventPrimaryActionTriggered];
    return (__bridge_retained void *)header;
}

void day_uikit_disclosure_title(DayDisclosureHeader *header, NSString *title) {
    setTitle(header, title);
}

void day_uikit_disclosure_expanded(DayDisclosureHeader *header, bool expanded) {
    [header showExpanded:expanded animated:YES];
}
