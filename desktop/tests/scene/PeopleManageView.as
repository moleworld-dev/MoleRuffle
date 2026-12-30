package com.view.MapManageView {
    import flash.display.Sprite;
    import flash.events.Event;
    public class TailButtonView extends Sprite {
        public var calls:int = 0;
        public function hideTarget(e:Event):void { calls++; }
        public function showTarget(e:Event):void { calls++; }
        public function unrelated(e:Event):void { calls++; }
    }
}
package com.view.PeopleView {
    import flash.display.MovieClip;
    import flash.events.Event;
    import com.view.MapManageView.TailButtonView;

    public class PeopleManageView extends MovieClip {
        private var replaced:TailButtonView;
        private var round:int;
        private function checkLater(e:Event):void {
            if (++round == 1) {
                fire();
                trace("stillAttached=" + replaced.calls);
                removeChild(replaced);
            } else {
                fire();
                trace("removedLater=" + replaced.calls + "," + _hitBtn.calls);
                removeEventListener(Event.ENTER_FRAME, checkLater);
            }
        }
        private var _hitBtn:TailButtonView;
        public var headTopBtn:TailButtonView;

        private function install():void {
            _hitBtn = new TailButtonView();
            headTopBtn = new TailButtonView();
            addEventListener("onGoStart", _hitBtn.hideTarget);
            addEventListener("onGoOver", _hitBtn.showTarget);
            addEventListener("onGoBreak", _hitBtn.showTarget);
            addEventListener("onGoEnterFrame", headTopBtn.showTarget);
            addEventListener("onGoBreak", headTopBtn.showTarget);
            addEventListener("onGoOver", headTopBtn.showTarget);
        }

        private function fire():void {
            for each (var action:String in ["onGoStart", "onGoOver", "onGoBreak", "onGoEnterFrame"])
                dispatchEvent(new Event(action));
        }

        public function PeopleManageView() {
            install();
            var old:TailButtonView = _hitBtn;
            var label:TailButtonView = headTopBtn;
            addChild(old);
            removeChild(old);
            fire();
            trace("detached=" + old.calls + "," + label.calls);
            addEventListener("onGoOver", old.unrelated);
            addEventListener("custom", label.showTarget);
            install();
            fire();
            dispatchEvent(new Event("custom"));
            trace("retired=" + old.calls + "," + label.calls);
            trace("current=" + _hitBtn.calls + "," + headTopBtn.calls);
            var live:TailButtonView = _hitBtn;
            addChild(live);
            install();
            fire();
            trace("attached=" + live.calls);
            replaced = live;
            addEventListener("onGoOver", replaced.unrelated);
            addEventListener(Event.ENTER_FRAME, checkLater);
        }
    }
}
