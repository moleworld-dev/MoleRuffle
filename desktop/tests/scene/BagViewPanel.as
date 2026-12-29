package {
    import flash.display.MovieClip;
    import flash.display.Sprite;
    import flash.utils.Dictionary;
    public class BagViewPanel extends MovieClip {
        public var preview:Sprite;
        public function bind(table:Dictionary, external:Sprite):void {
            preview = external;
            table[this] = true;
            addChild(preview);
            table[preview] = this;
            delete table[this];
        }
    }
}
