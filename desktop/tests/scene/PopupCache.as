package {
    import flash.display.*;
    import flash.events.*;

    public class PopupCache extends MovieClip {
        private var saved:Array = [];
        private var panel:Sprite;
        private var pinned:Sprite;
        private var frame:int;

        public function PopupCache() {
            pinned = tile(0x0000ff, 8);
            pinned.x = 56;
            addChild(pinned);
            addEventListener(Event.ENTER_FRAME, advance);
        }

        private function tile(color:uint, side:int):Sprite {
            var card:Sprite = new Sprite();
            card.graphics.beginFill(color);
            card.graphics.drawRect(0, 0, side, side);
            card.graphics.endFill();
            card.cacheAsBitmap = true;
            return card;
        }

        private function advance(e:Event):void {
            // 保留旧面板的脚本引用，并在同一帧重挂一直显示的角标。
            removeChild(pinned);
            addChild(pinned);
            if (panel) {
                removeChild(panel);
                panel = null;
            }
            if (frame < 40) {
                panel = new Sprite();
                panel.addChild(tile(frame % 2 ? 0x00ff00 : 0xff0000, 48));
                saved.push(panel);
            } else if (frame == 48 || frame == 49) {
                panel = saved[frame - 48];
            }
            if (panel) addChild(panel);
            frame++;
        }
    }
}
